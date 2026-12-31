use super::*;

const DEFAULT_PROJECT_THREAD_VISIBLE_CAP: usize = 60;
const SIDEBAR_VIRTUALIZE_THRESHOLD: usize = 32;

impl PiDesktopApp {
    pub(super) fn compute_sidebar_visible_indices(
        &self,
        query: &str,
    ) -> (usize, std::sync::Arc<Vec<usize>>) {
        let sidebar_sig = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            query.hash(&mut hasher);
            self.sidebar.task_filter.hash(&mut hasher);
            self.sidebar.show_archived_sessions.hash(&mut hasher);
            self.sidebar.sidebar_status_filter.hash(&mut hasher);
            (
                self.sidebar.sidebar_source_filter,
                self.sidebar.drafts_folder_expanded,
            )
                .hash(&mut hasher);
            self.preferences.sidebar_sort_mode.hash(&mut hasher);
            self.sidebar.sidebar_tag_filter.hash(&mut hasher);
            self.conversations.len().hash(&mut hasher);
            self.session.id.hash(&mut hasher);
            self.session.archived.hash(&mut hasher);
            self.session.pinned.hash(&mut hasher);
            self.session.messages.len().hash(&mut hasher);
            if self.sidebar.task_filter != TaskFilter::All {
                self.session
                    .messages
                    .last()
                    .map(|m| m.content.len())
                    .hash(&mut hasher);
            }
            for entry in &self.conversations {
                entry.id.hash(&mut hasher);
                entry.title.hash(&mut hasher);
                let (initiator, _, is_draft_only) = self.sidebar_session_source_meta(&entry.id);
                (initiator, is_draft_only).hash(&mut hasher);
                if entry.id != self.session.id {
                    if let Some(s) = self.session_history.get(&entry.id) {
                        true.hash(&mut hasher);
                        s.archived.hash(&mut hasher);
                        s.pinned.hash(&mut hasher);
                        s.messages.len().hash(&mut hasher);
                        if self.sidebar.task_filter != TaskFilter::All {
                            s.messages.last().map(|m| m.content.len()).hash(&mut hasher);
                        }
                    } else if let Some(sum) = self.session_summaries.get(&entry.id) {
                        false.hash(&mut hasher);
                        sum.archived.hash(&mut hasher);
                        sum.pinned.hash(&mut hasher);
                        sum.message_count.hash(&mut hasher);
                        sum.has_changes.hash(&mut hasher);
                        sum.has_errors.hash(&mut hasher);
                    }
                }
                if let Some(run) = self.active_runs.get(&entry.id) {
                    true.hash(&mut hasher);
                    run.pending_approval.is_some().hash(&mut hasher);
                } else {
                    false.hash(&mut hasher);
                }
                if let Some(state) = self.task_states.get(&entry.id) {
                    true.hash(&mut hasher);
                    state.file_changes.len().hash(&mut hasher);
                    state.error.is_some().hash(&mut hasher);
                } else {
                    false.hash(&mut hasher);
                }
                let is_unread = self.unread_completed_sessions.contains(&entry.id)
                    || self
                        .auto_state
                        .automation_inbox
                        .iter()
                        .any(|i| !i.archived && i.unread && i.session_id == entry.id);
                is_unread.hash(&mut hasher);
                if let Some(tag) = &self.sidebar.sidebar_tag_filter {
                    let has_tag = self
                        .preferences
                        .session_tags
                        .get(&entry.id)
                        .is_some_and(|tags| tags.iter().any(|t| t == tag))
                        || session_tags_contain(
                            if entry.id == self.session.id {
                                Some(&self.session)
                            } else {
                                self.session_history.get(&entry.id)
                            },
                            self.session_summaries.get(&entry.id),
                            tag,
                        );
                    has_tag.hash(&mut hasher);
                }
            }
            hasher.finish()
        };
        if let Some(hit) = self.caches.sidebar_list_cache.borrow().as_ref().and_then(
            |(sig, cached_archived, cached_indices)| {
                (*sig == sidebar_sig)
                    .then(|| (*cached_archived, std::sync::Arc::clone(cached_indices)))
            },
        ) {
            return hit;
        }

        let mut archived = 0usize;
        let mut indices = Vec::with_capacity(self.conversations.len());
        for (idx, entry) in self.conversations.iter().enumerate() {
            let session = if entry.id == self.session.id {
                Some(&self.session)
            } else {
                self.session_history.get(&entry.id)
            };
            let summary = self.session_summaries.get(&entry.id);
            let (has_history, messages, is_archived) = match session {
                Some(s) => (!s.messages.is_empty(), s.messages.as_slice(), s.archived),
                None => match summary {
                    Some(sum) => (sum.message_count > 0, &[][..], sum.archived),
                    None => (false, &[][..], false),
                },
            };
            if is_archived && has_history {
                archived += 1;
            }
            let running = self.is_session_executing(&entry.id);
            let has_draft = self.session_has_unsent_draft_payload(&entry.id);
            let (initiator, _, is_draft_only) = self.sidebar_session_source_meta(&entry.id);
            let state = self.task_states.get(&entry.id);
            let filter_match = match self.sidebar.task_filter {
                TaskFilter::WithChanges if session.is_none() => {
                    state.is_some_and(|s| !s.file_changes.is_empty())
                        || summary.is_some_and(|sum| sum.has_changes)
                }
                TaskFilter::WithErrors if session.is_none() => {
                    state.is_some_and(|s| s.error.is_some())
                        || summary.is_some_and(|sum| sum.has_errors)
                }
                _ => task_matches_filter(self.sidebar.task_filter, state, messages),
            };
            if (has_history || running || has_draft)
                && source_filter_matches(
                    self.sidebar.sidebar_source_filter,
                    initiator,
                    is_draft_only,
                )
                && (!is_archived || self.sidebar.show_archived_sessions)
                && (query.is_empty() || contains_ignore_case(&entry.title, query))
                && filter_match
                && match self.sidebar.sidebar_status_filter {
                    SidebarStatusFilter::All => true,
                    SidebarStatusFilter::Running => running,
                    SidebarStatusFilter::NeedsApproval => self.session_needs_approval(&entry.id),
                    SidebarStatusFilter::Pending => self.session_matches_pending_filter(&entry.id),
                    SidebarStatusFilter::Unread => {
                        self.unread_completed_sessions.contains(&entry.id)
                            || self
                                .auto_state
                                .automation_inbox
                                .iter()
                                .any(|i| !i.archived && i.unread && i.session_id == entry.id)
                    }
                    SidebarStatusFilter::Pinned => {
                        session.map_or_else(|| summary.is_some_and(|sum| sum.pinned), |s| s.pinned)
                    }
                }
                && self.sidebar.sidebar_tag_filter.as_ref().is_none_or(|tag| {
                    self.preferences
                        .session_tags
                        .get(&entry.id)
                        .is_some_and(|tags| tags.iter().any(|t| t == tag))
                        || session_tags_contain(session, summary, tag)
                })
            {
                indices.push(idx);
            }
        }
        let sort_mode = self.preferences.sidebar_sort_mode;
        let need_title = matches!(sort_mode, desktop_state::SidebarSortMode::Title);
        let mut keyed: Vec<(usize, bool, i64, i64, Option<String>)> = indices
            .into_iter()
            .map(|idx| {
                let entry = &self.conversations[idx];
                let (pinned, updated_at, created_at) = if entry.id == self.session.id {
                    (
                        self.session.pinned,
                        self.session.updated_at,
                        self.session.created_at,
                    )
                } else if let Some(s) = self.session_history.get(&entry.id) {
                    (s.pinned, s.updated_at, s.created_at)
                } else if let Some(sum) = self.session_summaries.get(&entry.id) {
                    (sum.pinned, sum.updated_at, sum.created_at)
                } else {
                    (false, 0, 0)
                };
                let title_key = need_title.then(|| entry.title.to_lowercase());
                (idx, pinned, updated_at, created_at, title_key)
            })
            .collect();
        keyed.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| match sort_mode {
                    desktop_state::SidebarSortMode::Recent => b.2.cmp(&a.2),
                    desktop_state::SidebarSortMode::Created => b.3.cmp(&a.3),
                    desktop_state::SidebarSortMode::Title => a.4.cmp(&b.4),
                })
                .then_with(|| a.0.cmp(&b.0))
        });
        let indices: Vec<usize> = keyed.into_iter().map(|k| k.0).collect();
        let arc_indices = std::sync::Arc::new(indices);
        *self.caches.sidebar_list_cache.borrow_mut() =
            Some((sidebar_sig, archived, std::sync::Arc::clone(&arc_indices)));
        (archived, arc_indices)
    }
}

pub(super) fn source_filter_matches(
    filter: cnx_protocol::SidebarSourceFilter,
    initiator: cnx_protocol::SessionInitiator,
    is_draft_only: bool,
) -> bool {
    match filter {
        cnx_protocol::SidebarSourceFilter::All => true,
        cnx_protocol::SidebarSourceFilter::UserOnly => {
            initiator == cnx_protocol::SessionInitiator::User
        }
        cnx_protocol::SidebarSourceFilter::AgentAndAuto => matches!(
            initiator,
            cnx_protocol::SessionInitiator::Automation
                | cnx_protocol::SessionInitiator::AgentDelegated
        ),
        cnx_protocol::SidebarSourceFilter::DraftsOnly => is_draft_only,
    }
}

pub(super) fn is_active_draft_fold_entry(
    messages_empty: bool,
    has_draft: bool,
    running: bool,
    pinned: bool,
) -> bool {
    messages_empty && has_draft && !running && !pinned
}

pub(super) fn sidebar_source_badge(
    initiator: cnx_protocol::SessionInitiator,
    is_zh: bool,
) -> Option<&'static str> {
    match initiator {
        cnx_protocol::SessionInitiator::User => None,
        cnx_protocol::SessionInitiator::Automation => Some(if is_zh { "自动" } else { "Auto" }),
        cnx_protocol::SessionInitiator::AgentDelegated => {
            Some(if is_zh { "代办" } else { "Agent" })
        }
        cnx_protocol::SessionInitiator::Imported => Some(if is_zh { "导入" } else { "Import" }),
    }
}

pub(super) fn sidebar_initiator_tooltip_line(
    initiator: cnx_protocol::SessionInitiator,
    label: Option<&str>,
    is_zh: bool,
) -> String {
    let label = label.map(str::trim).filter(|label| !label.is_empty());
    match (initiator, is_zh) {
        (cnx_protocol::SessionInitiator::User, true) => "创建方式：用户手动发起".into(),
        (cnx_protocol::SessionInitiator::User, false) => "Created by: User".into(),
        (cnx_protocol::SessionInitiator::Automation, true) => label
            .map(|label| format!("创建方式：定时自动化（{label}）"))
            .unwrap_or_else(|| "创建方式：定时自动化".into()),
        (cnx_protocol::SessionInitiator::Automation, false) => label
            .map(|label| format!("Created by: Scheduled automation ({label})"))
            .unwrap_or_else(|| "Created by: Scheduled automation".into()),
        (cnx_protocol::SessionInitiator::AgentDelegated, true) => label
            .map(|label| format!("创建方式：Agent 代办（{label}）"))
            .unwrap_or_else(|| "创建方式：Agent 代办".into()),
        (cnx_protocol::SessionInitiator::AgentDelegated, false) => label
            .map(|label| format!("Created by: Agent delegation ({label})"))
            .unwrap_or_else(|| "Created by: Agent delegation".into()),
        (cnx_protocol::SessionInitiator::Imported, true) => "创建方式：外部导入".into(),
        (cnx_protocol::SessionInitiator::Imported, false) => "Created by: External import".into(),
    }
}

impl PiDesktopApp {
    pub(crate) fn open_zero_git_scratchpad_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cnx_runtime::scratchpad::ensure_default_scratchpad_workspace() {
            Ok(dir) => {
                self.preferences
                    .trusted_workspaces
                    .insert(cnx_app::workspace_trust::canonical_workspace_key(&dir));
                self.persist_active_session();
                self.select_project(Some(dir), window, cx);
            }
            Err(err) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("初始化零 Git 草稿箱失败：{err}")
                } else {
                    format!("Failed to initialize scratchpad: {err}")
                };
                cx.notify();
            }
        }
    }

    pub(crate) fn promote_active_scratchpad_to_git_action(&mut self, cx: &mut Context<Self>) {
        match cnx_runtime::scratchpad::promote_scratchpad_to_git_project(&self.workspace_dir, None)
        {
            Ok(repo_path) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("已将草稿箱升级为 Git 项目：{}", repo_path.display())
                } else {
                    format!(
                        "Promoted scratchpad to Git repository: {}",
                        repo_path.display()
                    )
                };
                cx.emit(projects::ProjectEvent::RefreshTree);
            }
            Err(err) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("升级 Git 项目失败：{err}")
                } else {
                    format!("Failed to promote scratchpad: {err}")
                };
            }
        }
        cx.notify();
    }
}

pub(super) const fn sidebar_should_virtualize_thread_rows(row_count: usize) -> bool {
    row_count > SIDEBAR_VIRTUALIZE_THRESHOLD
}

pub(super) fn external_thread_matches_sidebar_filters(
    thread: &projects::ProjectThreadItem,
    query: &str,
    show_archived: bool,
    status_filter: SidebarStatusFilter,
    task_filter: TaskFilter,
    tag_filter: Option<&str>,
    source_filter: cnx_protocol::SidebarSourceFilter,
) -> bool {
    if !source_filter_matches(source_filter, thread.initiator, thread.is_draft_only) {
        return false;
    }
    if let Some(tag) = tag_filter.map(str::trim).filter(|t| !t.is_empty()) {
        if !thread
            .tags
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(tag))
        {
            return false;
        }
    }
    if thread.archived && !show_archived {
        return false;
    }
    if !query.is_empty() && !contains_ignore_case(&thread.title, query) {
        return false;
    }
    let task_match = match task_filter {
        TaskFilter::All => true,
        TaskFilter::WithChanges => thread.has_changes || thread.has_worktree,
        TaskFilter::WithGoal => thread.has_goal,
        TaskFilter::WithErrors => thread.has_errors,
    };
    if !task_match {
        return false;
    }
    match status_filter {
        SidebarStatusFilter::All => true,
        SidebarStatusFilter::Running => thread.running,
        SidebarStatusFilter::NeedsApproval => thread.needs_approval,
        SidebarStatusFilter::Pending => {
            thread.needs_approval
                || thread.has_errors
                || thread.unread
                || (thread.has_changes && !thread.running)
        }
        SidebarStatusFilter::Pinned => thread.pinned,
        SidebarStatusFilter::Unread => thread.unread,
    }
}

pub(super) fn sort_external_project_threads(
    threads: &mut [&projects::ProjectThreadItem],
    sort_mode: desktop_state::SidebarSortMode,
) {
    threads.sort_by(|a, b| match sort_mode {
        desktop_state::SidebarSortMode::Recent => b
            .updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id)),
        desktop_state::SidebarSortMode::Created => b
            .created_at
            .cmp(&a.created_at)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id)),
        desktop_state::SidebarSortMode::Title => a
            .title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| b.updated_at.cmp(&a.updated_at)),
    });
}

pub(super) fn summarize_active_sidebar_filters(
    status_filter: SidebarStatusFilter,
    task_filter: TaskFilter,
    source_filter: cnx_protocol::SidebarSourceFilter,
    tag_filter: Option<&str>,
    show_archived: bool,
    archived_count: usize,
    is_zh: bool,
) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    match source_filter {
        cnx_protocol::SidebarSourceFilter::All => {}
        cnx_protocol::SidebarSourceFilter::UserOnly => parts.push(
            if is_zh {
                "仅用户发起"
            } else {
                "Only user"
            }
            .into(),
        ),
        cnx_protocol::SidebarSourceFilter::AgentAndAuto => parts.push(
            if is_zh {
                "Agent 代办与自动"
            } else {
                "Agent & auto"
            }
            .into(),
        ),
        cnx_protocol::SidebarSourceFilter::DraftsOnly => parts.push(
            if is_zh {
                "未发送草稿"
            } else {
                "Unsent drafts"
            }
            .into(),
        ),
    }
    match status_filter {
        SidebarStatusFilter::All => {}
        SidebarStatusFilter::Running => parts.push(if is_zh { "运行中" } else { "Running" }.into()),
        SidebarStatusFilter::NeedsApproval => parts.push(
            if is_zh {
                "待审批"
            } else {
                "Awaiting approval"
            }
            .into(),
        ),
        SidebarStatusFilter::Pending => parts.push(if is_zh { "待处理" } else { "Pending" }.into()),
        SidebarStatusFilter::Unread => parts.push(if is_zh { "未读" } else { "Unread" }.into()),
        SidebarStatusFilter::Pinned => parts.push(if is_zh { "仅看置顶" } else { "Pinned" }.into()),
    }
    match task_filter {
        TaskFilter::All => {}
        TaskFilter::WithChanges => parts.push(if is_zh { "有变更" } else { "With changes" }.into()),
        TaskFilter::WithGoal => parts.push(if is_zh { "含目标" } else { "With goal" }.into()),
        TaskFilter::WithErrors => parts.push(if is_zh { "出错" } else { "Errors" }.into()),
    }
    if let Some(tag) = tag_filter.filter(|t| !t.trim().is_empty()) {
        parts.push(format!("#{tag}"));
    }
    if show_archived {
        parts.push(if is_zh {
            format!("含已归档({archived_count})")
        } else {
            format!("Archived({archived_count})")
        });
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub(super) fn should_show_recents_section(
    active_is_standalone: bool,
    recents_count: usize,
) -> bool {
    active_is_standalone || recents_count > 0
}

pub(super) fn disambiguated_project_label(
    group_name: &str,
    root: &std::path::Path,
    duplicate_name: bool,
) -> String {
    if !duplicate_name {
        return group_name.to_string();
    }
    if let Some(parent_name) = root
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy())
        .filter(|s| !s.is_empty())
    {
        format!("{group_name} ({parent_name})")
    } else if let Some(parent_raw) = root
        .parent()
        .map(|p| p.to_string_lossy())
        .map(|s| s.trim_end_matches(['/', '\\']).to_string())
        .filter(|s| !s.is_empty())
    {
        format!("{group_name} ({parent_raw})")
    } else {
        group_name.to_string()
    }
}

impl PiDesktopApp {
    pub(crate) fn sidebar_effective_initiator(
        &self,
        session_id: &str,
        initiator: cnx_protocol::SessionInitiator,
        label: Option<&str>,
        source: cnx_runtime::SessionSource,
        title: &str,
    ) -> (cnx_protocol::SessionInitiator, Option<String>) {
        let (resolved, resolved_label) =
            cnx_protocol::effective_session_initiator(initiator, label, source, title);
        if resolved == cnx_protocol::SessionInitiator::User {
            if let Some(item) = self
                .auto_state
                .automation_inbox
                .iter()
                .find(|item| item.session_id == session_id)
            {
                return (
                    cnx_protocol::SessionInitiator::Automation,
                    Some(item.automation_name.clone()),
                );
            }
        }
        (resolved, resolved_label)
    }

    pub(crate) fn sidebar_session_source_meta(
        &self,
        session_id: &str,
    ) -> (cnx_protocol::SessionInitiator, Option<String>, bool) {
        let has_draft = self.session_has_unsent_draft_payload(session_id);
        if session_id == self.session.id {
            let s = &self.session;
            let (initiator, label) = self.sidebar_effective_initiator(
                session_id,
                s.initiator,
                s.initiator_label.as_deref(),
                s.source,
                &s.title,
            );
            return (initiator, label, s.messages.is_empty() && has_draft);
        }
        if let Some(s) = self.session_history.get(session_id) {
            let (initiator, label) = self.sidebar_effective_initiator(
                session_id,
                s.initiator,
                s.initiator_label.as_deref(),
                s.source,
                &s.title,
            );
            return (initiator, label, s.messages.is_empty() && has_draft);
        }
        if let Some(sum) = self.session_summaries.get(session_id) {
            let (initiator, label) = self.sidebar_effective_initiator(
                session_id,
                sum.initiator,
                sum.initiator_label.as_deref(),
                sum.source,
                &sum.title,
            );
            let has_draft = has_draft || sum.has_draft;
            return (initiator, label, sum.message_count == 0 && has_draft);
        }
        (cnx_protocol::SessionInitiator::User, None, false)
    }

    pub(super) fn session_matches_pending_filter(&self, session_id: &str) -> bool {
        self.session_needs_approval(session_id)
            || self
                .task_states
                .get(session_id)
                .and_then(|s| s.error.as_deref())
                .is_some_and(|e| {
                    crate::workbench::run_notice::parse_iteration_limit_error(e).is_none()
                })
            || self.unread_completed_sessions.contains(session_id)
            || self
                .auto_state
                .automation_inbox
                .iter()
                .any(|i| !i.archived && i.unread && i.session_id == session_id)
            || (self
                .task_states
                .get(session_id)
                .is_some_and(|s| !s.file_changes.is_empty() && s.error.is_none())
                && !self.is_session_executing(session_id))
    }

    pub(super) fn sidebar_filter_sort_button(
        &self,
        archived_count: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let has_non_default_filter = self.sidebar.task_filter != TaskFilter::All
            || self.sidebar.sidebar_status_filter != SidebarStatusFilter::All
            || self.sidebar.sidebar_source_filter != cnx_protocol::SidebarSourceFilter::All
            || self.sidebar.sidebar_tag_filter.is_some();
        let filter_btn_active = has_non_default_filter
            || self.sidebar.sidebar_batch_mode
            || self.sidebar.show_archived_sessions;
        let mut all_tags: Vec<String> = self
            .preferences
            .session_tags
            .values()
            .flatten()
            .cloned()
            .collect();
        all_tags.sort();
        all_tags.dedup();
        all_tags.truncate(8);

        icon_button(
            "filter-tasks",
            self.tr("筛选与排序", "Filter & Sort"),
            Glyph::SlidersHorizontal,
        )
        .selected(filter_btn_active)
        .dropdown_menu_with_anchor(Anchor::BottomLeft, {
            let app = cx.entity().downgrade();
            let active_task_filter = self.sidebar.task_filter;
            let active_status_filter = self.sidebar.sidebar_status_filter;
            let active_source_filter = self.sidebar.sidebar_source_filter;
            let active_tag = self.sidebar.sidebar_tag_filter.clone();
            let active_sort = self.preferences.sidebar_sort_mode;
            let show_archived = self.sidebar.show_archived_sessions;
            let batch_mode = self.sidebar.sidebar_batch_mode;
            let is_zh = self.language == Language::Chinese;

            let all_label = self.tr("全部对话", "All threads");
            let source_all_label = self.tr("全部来源", "All sources");
            let user_only_label = self.tr("仅用户发起", "Only user");
            let agent_auto_label = self.tr("Agent 代办与自动", "Agent & auto");
            let drafts_label = self.tr("未发送草稿", "Unsent drafts");
            let running_label = self.tr("运行中", "Running");
            let approval_label = self.tr("待审批", "Awaiting approval");
            let pending_label = self.tr(
                "待处理（审批/失败/待验收）",
                "Pending (approval/failed/review)",
            );
            let unread_label = self.tr("未读", "Unread");
            let pinned_label = self.tr("仅看置顶", "Pinned only");

            let changes_label = self.tr("有文件变更", "With file changes");
            let goal_label = self.tr("含持续目标", "With active goal");
            let errors_label = self.tr("出错对话", "With errors");

            let sort_recent_lbl = self.tr("排序：最近活跃", "Sort: Updated");
            let sort_created_lbl = self.tr("排序：创建时间", "Sort: Created");
            let sort_title_lbl = self.tr("排序：按标题", "Sort: Title");
            let batch_lbl = self.tr("批量选择…", "Batch select…");

            move |menu, _, _| {
                let app_reset = app.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new(all_label)
                        .checked(!has_non_default_filter)
                        .on_click(move |_, _, cx| {
                            let _ = app_reset.update(cx, |this, cx| {
                                this.sidebar.task_filter = TaskFilter::All;
                                this.sidebar.sidebar_status_filter = SidebarStatusFilter::All;
                                this.sidebar.sidebar_source_filter =
                                    cnx_protocol::SidebarSourceFilter::All;
                                this.sidebar.sidebar_tag_filter = None;
                                this.notify_sidebar(cx);
                            });
                        }),
                );

                let source_entries = [
                    (cnx_protocol::SidebarSourceFilter::All, source_all_label),
                    (cnx_protocol::SidebarSourceFilter::UserOnly, user_only_label),
                    (
                        cnx_protocol::SidebarSourceFilter::AgentAndAuto,
                        agent_auto_label,
                    ),
                    (cnx_protocol::SidebarSourceFilter::DraftsOnly, drafts_label),
                ];
                menu = menu.separator();
                for (sf, label) in source_entries {
                    let app_sf = app.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(active_source_filter == sf)
                            .on_click(move |_, _, cx| {
                                let _ = app_sf.update(cx, |this, cx| {
                                    this.sidebar.sidebar_source_filter = sf;
                                    this.notify_sidebar(cx);
                                });
                            }),
                    );
                }

                menu = menu.separator();
                let status_entries = [
                    (SidebarStatusFilter::Running, running_label),
                    (SidebarStatusFilter::NeedsApproval, approval_label),
                    (SidebarStatusFilter::Pending, pending_label),
                    (SidebarStatusFilter::Unread, unread_label),
                    (SidebarStatusFilter::Pinned, pinned_label),
                ];
                for (sf, label) in status_entries {
                    let app_sf = app.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(active_status_filter == sf)
                            .on_click(move |_, _, cx| {
                                let _ = app_sf.update(cx, |this, cx| {
                                    this.sidebar.sidebar_status_filter =
                                        if this.sidebar.sidebar_status_filter == sf {
                                            SidebarStatusFilter::All
                                        } else {
                                            sf
                                        };
                                    this.notify_sidebar(cx);
                                });
                            }),
                    );
                }

                menu = menu.separator();
                let task_entries = [
                    (TaskFilter::WithChanges, changes_label),
                    (TaskFilter::WithGoal, goal_label),
                    (TaskFilter::WithErrors, errors_label),
                ];
                for (tf, label) in task_entries {
                    let app_tf = app.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(active_task_filter == tf)
                            .on_click(move |_, _, cx| {
                                let _ = app_tf.update(cx, |this, cx| {
                                    this.sidebar.task_filter = if this.sidebar.task_filter == tf {
                                        TaskFilter::All
                                    } else {
                                        tf
                                    };
                                    this.notify_sidebar(cx);
                                });
                            }),
                    );
                }

                if !all_tags.is_empty() {
                    menu = menu.separator();
                    for tag in &all_tags {
                        let app_tag = app.clone();
                        let tag_val = tag.clone();
                        let checked = active_tag.as_deref() == Some(tag.as_str());
                        menu = menu.item(
                            PopupMenuItem::new(format!("#{tag}"))
                                .checked(checked)
                                .on_click(move |_, _, cx| {
                                    let _ = app_tag.update(cx, |this, cx| {
                                        this.set_sidebar_tag_filter(Some(tag_val.clone()), cx);
                                    });
                                }),
                        );
                    }
                }

                menu = menu.separator();
                let sort_entries = [
                    (desktop_state::SidebarSortMode::Recent, sort_recent_lbl),
                    (desktop_state::SidebarSortMode::Created, sort_created_lbl),
                    (desktop_state::SidebarSortMode::Title, sort_title_lbl),
                ];
                for (sm, label) in sort_entries {
                    let app_sm = app.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(active_sort == sm)
                            .on_click(move |_, _, cx| {
                                let _ = app_sm.update(cx, |this, cx| {
                                    this.set_sidebar_sort_mode_action(sm, cx);
                                });
                            }),
                    );
                }

                menu = menu.separator();
                if archived_count > 0 || show_archived {
                    let app_arch = app.clone();
                    let arch_lbl = if is_zh {
                        format!("显示已归档 ({archived_count})")
                    } else {
                        format!("Show archived ({archived_count})")
                    };
                    menu = menu.item(
                        PopupMenuItem::new(arch_lbl)
                            .checked(show_archived)
                            .on_click(move |_, _, cx| {
                                let _ = app_arch.update(cx, |this, cx| {
                                    this.sidebar.show_archived_sessions =
                                        !this.sidebar.show_archived_sessions;
                                    this.notify_sidebar(cx);
                                });
                            }),
                    );
                }

                let app_batch = app.clone();
                menu.item(PopupMenuItem::new(batch_lbl).checked(batch_mode).on_click(
                    move |_, _, cx| {
                        let _ = app_batch.update(cx, |this, cx| {
                            this.toggle_sidebar_batch_mode(cx);
                        });
                    },
                ))
            }
        })
    }

    fn is_conversation_pinned(&self, id: &str) -> bool {
        if id == self.session.id {
            self.session.pinned
        } else if let Some(s) = self.session_history.get(id) {
            s.pinned
        } else if let Some(sum) = self.session_summaries.get(id) {
            sum.pinned
        } else {
            false
        }
    }

    pub(super) fn sidebar_projects_and_tasks_list(
        &self,
        visible_conversations: &[&ConversationItem],
        archived_count: usize,
        query: &str,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_zh = self.language == Language::Chinese;
        let sort_mode = self.preferences.sidebar_sort_mode;
        let status_filter = self.sidebar.sidebar_status_filter;
        let source_filter = self.sidebar.sidebar_source_filter;
        let task_filter = self.sidebar.task_filter;
        let show_archived = self.sidebar.show_archived_sessions;
        let tag_filter = self.sidebar.sidebar_tag_filter.as_deref();

        let active_is_standalone = self.is_standalone_active_workspace();
        let standalone_root = if active_is_standalone {
            self.workspace_dir.clone()
        } else {
            projects::standalone_workspace_dir()
        };
        let standalone_badge = self.tr("独立", "Standalone");

        // Partition active workspace threads into top-level Pinned vs inline Project/Recents threads.
        let mut pinned_active: Vec<&ConversationItem> = Vec::new();
        let mut unpinned_active: Vec<&ConversationItem> = Vec::new();
        for &entry in visible_conversations {
            if self.is_conversation_pinned(&entry.id) {
                pinned_active.push(entry);
            } else {
                unpinned_active.push(entry);
            }
        }
        let mut active_drafts: Vec<&ConversationItem> = Vec::new();
        let fold_active_drafts = source_filter != cnx_protocol::SidebarSourceFilter::DraftsOnly
            && query.trim().is_empty();
        if fold_active_drafts {
            unpinned_active.retain(|entry| {
                let (_, _, is_draft_only) = self.sidebar_session_source_meta(&entry.id);
                let running = self.is_session_executing(&entry.id);
                if is_active_draft_fold_entry(true, is_draft_only, running, false) {
                    active_drafts.push(entry);
                    false
                } else {
                    true
                }
            });
        }

        // Collect pinned threads from non-active projects (and standalone Recents when inactive)
        // so Pinned acts as a true global section.
        let mut pinned_external: Vec<(&PathBuf, &str, &projects::ProjectThreadItem)> = Vec::new();
        for group in &self.project_nav.project_tree_groups {
            if !active_is_standalone && group.root == self.workspace_dir {
                continue;
            }
            for thread in &group.threads {
                if thread.pinned
                    && external_thread_matches_sidebar_filters(
                        thread,
                        query,
                        show_archived,
                        status_filter,
                        task_filter,
                        tag_filter,
                        source_filter,
                    )
                {
                    pinned_external.push((&group.root, group.name.as_str(), thread));
                }
            }
        }
        if !active_is_standalone {
            for thread in &self.project_nav.standalone_threads {
                if thread.pinned
                    && external_thread_matches_sidebar_filters(
                        thread,
                        query,
                        show_archived,
                        status_filter,
                        task_filter,
                        tag_filter,
                        source_filter,
                    )
                {
                    pinned_external.push((&standalone_root, standalone_badge, thread));
                }
            }
        }
        pinned_external.sort_by(|a, b| match sort_mode {
            desktop_state::SidebarSortMode::Recent => b.2.updated_at.cmp(&a.2.updated_at),
            desktop_state::SidebarSortMode::Created => {
                b.2.created_at
                    .cmp(&a.2.created_at)
                    .then_with(|| b.2.updated_at.cmp(&a.2.updated_at))
            }
            desktop_state::SidebarSortMode::Title => {
                a.2.title.to_lowercase().cmp(&b.2.title.to_lowercase())
            }
        });

        let has_pinned_section = !pinned_active.is_empty() || !pinned_external.is_empty();

        let fallback_groups: Vec<projects::ProjectTreeGroup> =
            if self.project_nav.project_tree_groups.is_empty() && !active_is_standalone {
                vec![projects::ProjectTreeGroup {
                    root: self.workspace_dir.clone(),
                    name: self.workspace_name(),
                    is_active: true,
                    exists_on_disk: true,
                    threads: Vec::new(),
                }]
            } else {
                Vec::new()
            };
        let project_groups: &[projects::ProjectTreeGroup] =
            if self.project_nav.project_tree_groups.is_empty() {
                &fallback_groups
            } else {
                &self.project_nav.project_tree_groups
            };

        let mut name_counts: HashMap<&str, usize> = HashMap::with_capacity(project_groups.len());
        for g in project_groups {
            *name_counts.entry(g.name.as_str()).or_insert(0) += 1;
        }

        let filter_summary = summarize_active_sidebar_filters(
            status_filter,
            task_filter,
            self.sidebar.sidebar_source_filter,
            self.sidebar.sidebar_tag_filter.as_deref(),
            show_archived,
            archived_count,
            is_zh,
        );
        let has_active_filter = filter_summary.is_some();

        let mut root = div().v_flex().flex_1().min_h_0();

        let nav_ext_slots = self
            .effective_extension_slots(crate::extension_slots::ExtensionSlotSurface::NavPrimary);
        if !nav_ext_slots.is_empty() {
            root =
                root.child(
                    div()
                        .flex_shrink_0()
                        .px_3()
                        .pt(px(4.))
                        .pb(px(2.))
                        .v_flex()
                        .gap(px(2.))
                        .children(nav_ext_slots.into_iter().take(4).enumerate().map(
                            |(sidx, slot)| {
                                let glyph = Self::extension_slot_glyph(&slot.icon_name);
                                let badge_lbl = slot.badge.format_label();
                                let stopped = slot.needs_reload_action();
                                let ext_id = slot.extension_id.clone();
                                let title = slot.title.clone();
                                div()
                                    .id(format!("sb-nav-ext-slot-{sidx}"))
                                    .h(px(26.))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .hover(|s| s.bg(rgba(c.hover)))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                Icon::new(glyph)
                                                    .size(px(13.))
                                                    .text_color(rgba(c.foreground_subtle)),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.5))
                                                    .text_color(rgb(c.text_primary))
                                                    .child(title),
                                            ),
                                    )
                                    .when_some(badge_lbl, |row, b| {
                                        row.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded_full()
                                                .bg(rgba(c.progress_surface))
                                                .text_size(px(10.))
                                                .font_medium()
                                                .text_color(rgb(c.progress_foreground))
                                                .child(b),
                                        )
                                    })
                                    .when(stopped, |row| {
                                        row.child(
                                            Button::new(format!("sb-ext-reload-{sidx}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("重载", "Reload"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.reload_extension_slot(ext_id.clone(), cx);
                                                })),
                                        )
                                    })
                            },
                        )),
                );
        }

        // Contextual single-line status bar ONLY when a filter or batch selection is active.
        if let Some(summary_text) = filter_summary {
            root = root.child(
                div().flex_shrink_0().px_3().pt(px(8.)).pb(px(2.)).child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(rgba(c.card_user_bg))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(rgba(c.foreground_subtle))
                                .child(summary_text),
                        )
                        .child(
                            Button::new("sb-reset-filters")
                                .ghost()
                                .xsmall()
                                .h(px(18.))
                                .px(px(5.))
                                .child(self.tr("清除", "Reset"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sidebar.sidebar_status_filter = SidebarStatusFilter::All;
                                    this.sidebar.task_filter = TaskFilter::All;
                                    this.sidebar.sidebar_source_filter =
                                        cnx_protocol::SidebarSourceFilter::All;
                                    this.sidebar.sidebar_tag_filter = None;
                                    this.sidebar.show_archived_sessions = false;
                                    this.sidebar.drafts_folder_expanded = false;
                                    this.notify_sidebar(cx);
                                })),
                        ),
                ),
            );
        }

        if self.sidebar.sidebar_batch_mode {
            let count = self.sidebar.sidebar_selected_ids.len();
            let count_lbl = if is_zh {
                format!("已选 {count} 项")
            } else {
                format!("{count} selected")
            };
            root = root.child(
                div().flex_shrink_0().px_3().pt(px(6.)).pb(px(2.)).child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(rgba(c.card_user_bg))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(count_lbl),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .when(count > 0, |row| {
                                    row.child(
                                        Button::new("sb-batch-archive-btn")
                                            .outline()
                                            .xsmall()
                                            .h(px(20.))
                                            .px(px(6.))
                                            .child(self.tr("归档", "Archive"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.archive_selected_sessions(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("sb-batch-done-btn")
                                        .ghost()
                                        .xsmall()
                                        .h(px(20.))
                                        .px(px(6.))
                                        .child(self.tr("完成", "Done"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_sidebar_batch_mode(cx);
                                        })),
                                ),
                        ),
                ),
            );
        }

        // Single unified scrollable tree: [Pinned (when non-empty)] -> [Projects + inline threads] -> [Codex import hints]
        let mut scroll = div()
            .id("sidebar-projects-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .px_2()
            .pb_2();

        if has_pinned_section {
            scroll =
                scroll.child(
                    div()
                        .id("sidebar-pinned-section")
                        .v_flex()
                        .gap(px(1.))
                        .pb(px(4.))
                        .child(
                            div()
                                .pt(px(12.))
                                .px_2()
                                .h(px(26.))
                                .h_flex()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr("置顶", "Pinned")),
                                ),
                        )
                        .children(pinned_active.iter().map(|entry| {
                            self.render_sidebar_conversation_row(&entry.id, true, c, cx)
                        }))
                        .children(pinned_external.into_iter().map(
                            |(proj_root, proj_name, thread)| {
                                self.render_external_project_thread_row(
                                    proj_root,
                                    Some(proj_name),
                                    thread,
                                    true,
                                    c,
                                    cx,
                                )
                            },
                        )),
                );
        }

        scroll = scroll
            .child(
                div()
                    .pt(if has_pinned_section { px(10.) } else { px(12.) })
                    .px_2()
                    .h(px(28.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_medium()
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("项目", "Projects")),
                    )
                    .child({
                        let all_collapsed = self.are_all_projects_collapsed();
                        let has_groups = !self.project_nav.project_tree_groups.is_empty();
                        let collapse_all_lbl = if all_collapsed {
                            self.tr("展开全部项目", "Expand all projects")
                        } else {
                            self.tr("折叠全部项目", "Collapse all projects")
                        };
                        let app_add = cx.entity().downgrade();
                        let open_folder_lbl =
                            self.tr("打开本地文件夹...", "Open Local Folder...");
                        let attach_extra_top_lbl =
                            self.tr("关联附加目录到当前项目…", "Attach Folder to Active Project…");
                        let clone_gh_lbl =
                            self.tr("从 GitHub 克隆...", "Clone from GitHub...");
                        let import_codex_lbl =
                            self.tr("从 Codex 导入...", "Import from Codex...");
                        let standalone_chat_lbl =
                            self.tr("新建无项目独立会话", "New Standalone Thread");
                        let scratchpad_lbl =
                            self.tr("打开零 Git 草稿箱 (Scratchpad)", "Open Zero-Git Scratchpad");
                        let promote_scratchpad_lbl =
                            self.tr("将当前草稿箱升级为 Git 项目", "Promote Scratchpad to Git Repo");
                        let active_is_scratchpad =
                            cnx_runtime::scratchpad::is_scratchpad_workspace(&self.workspace_dir);
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(2.))
                            .when(has_groups, |row| {
                                row.child(
                                    Button::new("toggle-collapse-all-projects")
                                        .ghost()
                                        .small()
                                        .w(px(22.))
                                        .h(px(22.))
                                        .p_0()
                                        .flex_shrink_0()
                                        .icon(if all_collapsed {
                                            Glyph::ChevronRight
                                        } else {
                                            Glyph::ChevronDown
                                        })
                                        .tooltip(collapse_all_lbl)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_collapse_all_projects(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("new-project")
                                    .ghost()
                                    .small()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .p_0()
                                    .flex_shrink_0()
                                    .icon(Glyph::Plus)
                                    .tooltip(self.tr("添加项目", "Add Project"))
                                    .disabled(self.project_nav.project_selecting)
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopRight,
                                        move |menu, _, _| {
                                            let app1 = app_add.clone();
                                            let app2 = app_add.clone();
                                            let app3 = app_add.clone();
                                            let app4 = app_add.clone();
                                            let menu = menu
                                                .item(
                                                    PopupMenuItem::new(open_folder_lbl).on_click(
                                                        move |_, window, cx| {
                                                            let _ =
                                                                app1.update(cx, |this, cx| {
                                                                    this.select_project(
                                                                        None, window, cx,
                                                                    );
                                                                });
                                                        },
                                                    ),
                                                )
                                                .item(
                                                    PopupMenuItem::new(clone_gh_lbl).on_click(
                                                        move |_, window, cx| {
                                                            let _ =
                                                                app2.update(cx, |this, cx| {
                                                                    this.open_clone_repo_modal(
                                                                        None, window, cx,
                                                                    );
                                                                });
                                                        },
                                                    ),
                                                )
                                                .item(
                                                    PopupMenuItem::new(import_codex_lbl).on_click(
                                                        move |_, window, cx| {
                                                            let _ =
                                                                app3.update(cx, |this, cx| {
                                                                    this.open_codex_import_wizard(
                                                                        window, cx,
                                                                    );
                                                                });
                                                        },
                                                    ),
                                                );
                                            let app_extra = app4.clone();
                                            let app_standalone = app4.clone();
                                            let app_scratch = app4.clone();
                                            let app_promote = app4.clone();
                                            let mut menu = menu
                                                .separator()
                                                .item(
                                                    PopupMenuItem::new(scratchpad_lbl).on_click(
                                                        move |_, window, cx| {
                                                            let _ = app_scratch.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.open_zero_git_scratchpad_action(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    ),
                                                )
                                                .item(
                                                    PopupMenuItem::new(standalone_chat_lbl)
                                                        .on_click(move |_, _, cx| {
                                                            let _ = app_standalone.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.start_standalone_conversation(
                                                                        cx,
                                                                    );
                                                                },
                                                            );
                                                        }),
                                                );
                                            if active_is_scratchpad {
                                                menu = menu.item(
                                                    PopupMenuItem::new(promote_scratchpad_lbl)
                                                        .on_click(move |_, _, cx| {
                                                            let _ = app_promote.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.promote_active_scratchpad_to_git_action(
                                                                        cx,
                                                                    );
                                                                },
                                                            );
                                                        }),
                                                );
                                            }
                                            if !active_is_standalone {
                                                menu = menu.item(
                                                    PopupMenuItem::new(attach_extra_top_lbl)
                                                        .on_click(move |_, _, cx| {
                                                            let _ = app_extra.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.pick_and_attach_additional_workspace(cx);
                                                                },
                                                            );
                                                        }),
                                                );
                                            }
                                            if has_groups {
                                                menu = menu.item(
                                                    PopupMenuItem::new(collapse_all_lbl).on_click(
                                                        move |_, _, cx| {
                                                            let _ =
                                                                app4.update(cx, |this, cx| {
                                                                    this.toggle_collapse_all_projects(
                                                                        cx,
                                                                    );
                                                                });
                                                        },
                                                    ),
                                                );
                                            }
                                            menu
                                        },
                                    ),
                            )
                    }),
            )
            .child(
                div()
                    .id("history-list")
                    .v_flex()
                    .gap(px(2.))
                    .pt(px(2.))
                    .when(project_groups.is_empty(), |list| {
                        list.child(
                            div()
                                .px_2()
                                .py(px(4.))
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtlest))
                                .child(self.tr("尚未添加本地项目", "No local projects yet")),
                        )
                    })
                    .children(project_groups.iter().map(|group| {
                        let is_collapsed =
                            self.project_nav.collapsed_projects.contains(&group.root);
                        let active_group = !active_is_standalone
                            && desktop_state::same_workspace_identity(&group.root, &self.workspace_dir);
                        let duplicate_name =
                            name_counts.get(group.name.as_str()).copied().unwrap_or(0) > 1;
                        let display_proj_name = disambiguated_project_label(
                            &group.name,
                            &group.root,
                            duplicate_name,
                        );
                        let root_for_toggle = group.root.clone();
                        let root_for_new = group.root.clone();
                        let root_for_wt = group.root.clone();
                        let running_count = if active_group {
                            self.active_runs.len()
                        } else {
                            group.threads.iter().filter(|t| t.running).count()
                        };

                        let mut external_unpinned: Vec<&projects::ProjectThreadItem> =
                            if !active_group && !is_collapsed {
                                group
                                    .threads
                                    .iter()
                                    .filter(|t| {
                                        !t.pinned
                                            && external_thread_matches_sidebar_filters(
                                                t,
                                                query,
                                                show_archived,
                                                status_filter,
                                                task_filter,
                                                tag_filter,
                                                source_filter,
                                            )
                                    })
                                    .collect()
                            } else {
                                Vec::new()
                            };
                        if !external_unpinned.is_empty() {
                            sort_external_project_threads(&mut external_unpinned, sort_mode);
                        }

                        let app = cx.entity().downgrade();
                        let new_thread_lbl = self.tr("新建对话", "New Thread");
                        let new_wt_lbl =
                            self.tr("新建 Worktree 隔离对话", "New Worktree Thread");
                        let remote_enabled = self.remote_sandbox_plugin_enabled();
                        let new_remote_lbl =
                            self.tr("新建远程容器对话", "New Remote Sandbox Thread");
                        let active_eff_remote = active_group.then(|| self.effective_direct_remote().clone());
                        let ssh_hosts_for_menu: Vec<(String, String)> = if active_group {
                            self.sync_remote
                                .ssh_discovered_hosts
                                .iter()
                                .take(5)
                                .map(|e| (e.alias.clone(), e.target_spec()))
                                .collect()
                        } else {
                            Vec::new()
                        };
                        let bind_local_lbl = self.tr("执行目标：本地 (Local)", "Target: Local");
                        let handoff_ssh_lbl = self.tr("本地 ⇄ SSH 无缝移交", "Handoff Local ⇄ SSH");
                        let is_zh_menu = self.language == Language::Chinese;

                        let mut group_col = div()
                            .id(format!("proj-group-{}", group.root.to_string_lossy()))
                            .v_flex()
                            .w_full()
                            .gap(px(1.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .w_full()
                                    .child(
                                        Button::new(format!(
                                            "proj-hdr-{}",
                                            group.root.to_string_lossy()
                                        ))
                                        .ghost()
                                        .small()
                                        .h(px(30.))
                                        .rounded(SIDEBAR_NAV_RADIUS)
                                        .justify_start()
                                        .px(px(6.))
                                        .flex_1()
                                        .min_w_0()
                                        .tooltip(group.root.display().to_string())
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    Icon::new(if is_collapsed {
                                                        Glyph::ChevronRight
                                                    } else {
                                                        Glyph::ChevronDown
                                                    })
                                                    .size(px(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .flex_shrink_0(),
                                                )
                                                .child(
                                                    Icon::new(Glyph::Folder)
                                                        .size(px(15.))
                                                        .text_color(if active_group {
                                                            gpui::Hsla::from(rgb(c.text_primary))
                                                        } else {
                                                            gpui::Hsla::from(rgba(
                                                                c.foreground_subtle,
                                                            ))
                                                        })
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .truncate()
                                                        .text_size(px(13.5))
                                                        .text_color(if active_group {
                                                            gpui::Hsla::from(rgb(c.text_primary))
                                                        } else {
                                                            gpui::Hsla::from(rgba(
                                                                c.foreground_subtle,
                                                            ))
                                                        })
                                                        .when(active_group, |d| d.font_medium())
                                                        .child(display_proj_name),
                                                )
                                                .when(!group.exists_on_disk, |row| {
                                                    row.child(
                                                        div()
                                                            .px(px(4.))
                                                            .py(px(1.))
                                                            .rounded(px(4.))
                                                            .bg(rgba(c.card_user_bg))
                                                            .text_size(px(9.5))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(self.tr("离线", "Offline")),
                                                    )
                                                })
                                                .when_some(
                                                    active_eff_remote
                                                        .as_ref()
                                                        .filter(|r| r.enabled && !r.target.trim().is_empty()),
                                                    |row, r| {
                                                        row.child(
                                                            div()
                                                                .px(px(5.))
                                                                .py(px(1.))
                                                                .rounded(px(4.))
                                                                .bg(rgba(c.card_user_bg))
                                                                .text_size(px(9.5))
                                                                .text_color(rgb(c.accent_green))
                                                                .child(format!("{}:{}", r.mode.label(), r.target.trim())),
                                                        )
                                                    },
                                                )
                                                .when(running_count > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded_full()
                                                            .bg(rgba(c.card_user_bg))
                                                            .text_size(px(10.))
                                                            .text_color(rgb(c.accent_green))
                                                            .child(format!("{running_count}")),
                                                    )
                                                }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_project_collapse(
                                                root_for_toggle.clone(),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        Button::new(format!(
                                            "proj-add-{}",
                                            group.root.to_string_lossy()
                                        ))
                                        .ghost()
                                        .small()
                                        .w(px(24.))
                                        .h(px(24.))
                                        .p_0()
                                        .flex_shrink_0()
                                        .icon(Glyph::Plus)
                                        .tooltip(new_thread_lbl)
                                        .dropdown_menu_with_anchor(
                                            Anchor::TopRight,
                                            move |menu, _, _| {
                                                let app1 = app.clone();
                                                let app2 = app.clone();
                                                let app3 = app.clone();
                                                let r1 = root_for_new.clone();
                                                let r2 = root_for_wt.clone();
                                                let r3 = root_for_wt.clone();
                                                let menu = menu
                                                    .item(
                                                        PopupMenuItem::new(new_thread_lbl)
                                                            .on_click(move |_, _, cx| {
                                                                let _ = app1.update(
                                                                    cx,
                                                                    |this, cx| {
                                                                        this.open_project_thread(
                                                                            r1.clone(),
                                                                            None,
                                                                            true,
                                                                            false,
                                                                            cx,
                                                                        );
                                                                    },
                                                                );
                                                            }),
                                                    )
                                                    .item(
                                                        PopupMenuItem::new(new_wt_lbl).on_click(
                                                            move |_, _, cx| {
                                                                let _ = app2.update(
                                                                    cx,
                                                                    |this, cx| {
                                                                        this.open_project_thread(
                                                                            r2.clone(),
                                                                            None,
                                                                            false,
                                                                            true,
                                                                            cx,
                                                                        );
                                                                    },
                                                                );
                                                            },
                                                        ),
                                                    );
                                                let menu = if remote_enabled {
                                                    menu.item(
                                                        PopupMenuItem::new(new_remote_lbl)
                                                            .on_click(move |_, window, cx| {
                                                                let _ = app3.update(
                                                                    cx,
                                                                    |_this, cx| {
                                                                        let dir = r3.clone();
                                                                        let worker = cx
                                                                            .background_executor()
                                                                            .spawn(async move {
                                                                                let mut cmd = std::process::Command::new("git");
                                                                                cnx_protocol::hide_std_console_window(&mut cmd);
                                                                                cmd.args(["remote", "get-url", "origin"])
                                                                                    .current_dir(&dir);
                                                                                crate::file_browser::run_std_command_bounded(
                                                                                    &mut cmd,
                                                                                    "git remote get-url",
                                                                                    std::time::Duration::from_secs(5),
                                                                                    16 * 1024,
                                                                                )
                                                                                .ok()
                                                                                .filter(|o| o.status.success())
                                                                                .map(|o| {
                                                                                    String::from_utf8_lossy(&o.stdout)
                                                                                        .trim()
                                                                                        .to_string()
                                                                                })
                                                                                .filter(|s| !s.is_empty())
                                                                            });
                                                                        cx.spawn_in(
                                                                            window,
                                                                            async move |this, cx| {
                                                                                let repo_url =
                                                                                    worker.await;
                                                                                let _ = this.update_in(
                                                                                    cx,
                                                                                    |this, window, cx| {
                                                                                        this.new_remote_sandbox_conversation(
                                                                                            repo_url,
                                                                                            window,
                                                                                            cx,
                                                                                        );
                                                                                    },
                                                                                );
                                                                            },
                                                                        )
                                                                        .detach();
                                                                    },
                                                                );
                                                            }),
                                                    )
                                                } else {
                                                    menu
                                                };
                                                let menu = if active_group {
                                                    let cur_remote_on = active_eff_remote
                                                        .as_ref()
                                                        .is_some_and(|r| r.enabled);
                                                    let cur_target = active_eff_remote
                                                        .as_ref()
                                                        .map(|r| r.target.clone())
                                                        .unwrap_or_default();
                                                    let app_local = app.clone();
                                                    let app_handoff = app.clone();
                                                    let mut m = menu
                                                        .separator()
                                                        .item(
                                                            PopupMenuItem::new(bind_local_lbl)
                                                                .checked(!cur_remote_on)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app_local.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.bind_active_project_ssh_host(None, cx);
                                                                        },
                                                                    );
                                                                }),
                                                        )
                                                        .item(
                                                            PopupMenuItem::new(handoff_ssh_lbl)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app_handoff.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.handoff_thread_local_ssh_action(cx);
                                                                        },
                                                                    );
                                                                }),
                                                        );
                                                    for (alias, spec) in &ssh_hosts_for_menu {
                                                        let app_ssh = app.clone();
                                                        let spec_bind = spec.clone();
                                                        let checked = cur_remote_on
                                                            && (cur_target == *spec
                                                                || cur_target == *alias);
                                                        let lbl = if is_zh_menu {
                                                            format!("绑定 SSH：{alias}")
                                                        } else {
                                                            format!("Bind SSH: {alias}")
                                                        };
                                                        m = m.item(
                                                            PopupMenuItem::new(lbl)
                                                                .checked(checked)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app_ssh.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.bind_active_project_ssh_host(
                                                                                Some(spec_bind.clone()),
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                        );
                                                    }
                                                    m
                                                } else {
                                                    menu
                                                };
                                                if active_group {
                                                    let app_attach = app.clone();
                                                    let attach_lbl = if is_zh {
                                                        "关联附加目录…"
                                                    } else {
                                                        "Attach Additional Folder…"
                                                    };
                                                    menu.separator().item(
                                                        PopupMenuItem::new(attach_lbl).on_click(
                                                            move |_, _, cx| {
                                                                let _ = app_attach.update(
                                                                    cx,
                                                                    |this, cx| {
                                                                        this.pick_and_attach_additional_workspace(cx);
                                                                    },
                                                                );
                                                            },
                                                        ),
                                                    )
                                                } else {
                                                    menu
                                                }
                                            },
                                        ),
                                    ),
                            );

                        if !is_collapsed {
                            if active_group {
                                if !self.project_overrides.additional_workspaces.is_empty() {
                                    group_col = group_col.child(
                                        div()
                                            .pl(px(22.))
                                            .pr(px(4.))
                                            .py(px(2.))
                                            .h_flex()
                                            .flex_wrap()
                                            .gap(px(4.))
                                            .children(
                                                self.project_overrides
                                                    .additional_workspaces
                                                    .iter()
                                                    .enumerate()
                                                    .map(|(extra_idx, raw_path)| {
                                                        let detach_path = raw_path.clone();
                                                        let folder_name = std::path::Path::new(raw_path)
                                                            .file_name()
                                                            .and_then(|n| n.to_str())
                                                            .unwrap_or(raw_path.as_str())
                                                            .to_string();
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(3.))
                                                            .pl(px(6.))
                                                            .pr(px(3.))
                                                            .py(px(1.))
                                                            .rounded(px(5.))
                                                            .bg(rgba(c.card_user_bg))
                                                            .child(
                                                                Icon::new(Glyph::Folder)
                                                                    .size(px(10.))
                                                                    .text_color(rgba(c.foreground_subtle)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .max_w(px(110.))
                                                                    .truncate()
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgba(c.foreground_subtle))
                                                                    .child(folder_name),
                                                            )
                                                            .child(
                                                                Button::new(format!("sb-detach-extra-{extra_idx}"))
                                                                    .ghost()
                                                                    .xsmall()
                                                                    .w(px(14.))
                                                                    .h(px(14.))
                                                                    .p_0()
                                                                    .icon(Glyph::X)
                                                                    .tooltip(format!("{} ({raw_path})", self.tr("移除关联目录", "Detach folder")))
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.remove_additional_workspace(&detach_path, cx);
                                                                    })),
                                                            )
                                                    }),
                                            ),
                                    );
                                }
                                if unpinned_active.is_empty() {
                                    if pinned_active.is_empty() && active_drafts.is_empty() {
                                        let empty_lbl = if !query.is_empty() || has_active_filter {
                                            self.tr("无匹配对话", "No matching threads")
                                        } else {
                                            self.tr("暂无对话", "No threads")
                                        };
                                        group_col = group_col.child(
                                            div()
                                                .pl(px(26.))
                                                .py(px(4.))
                                                .text_size(px(12.))
                                                .text_color(rgba(c.foreground_subtlest))
                                                .child(empty_lbl),
                                        );
                                    }
                                } else {
                                    let cap = if self.sidebar.show_all_project_threads {
                                        unpinned_active.len()
                                    } else {
                                        DEFAULT_PROJECT_THREAD_VISIBLE_CAP
                                            .min(unpinned_active.len())
                                    };
                                    let remaining = unpinned_active.len().saturating_sub(cap);
                                    let rows_container = if sidebar_should_virtualize_thread_rows(cap) {
                                        let ids_arc: std::sync::Arc<Vec<String>> = std::sync::Arc::new(
                                            unpinned_active[..cap]
                                                .iter()
                                                .map(|e| e.id.clone())
                                                .collect(),
                                        );
                                        let c_virt = *c;
                                        let list_h = ((cap as f32) * 29.0).min(420.0);
                                        let app_virt = cx.entity().downgrade();
                                        div()
                                            .pl(px(12.))
                                            .w_full()
                                            .child(
                                                gpui::uniform_list(
                                                    "sb-active-proj-virtual-threads",
                                                    ids_arc.len(),
                                                    move |range, _window, cx| {
                                                        app_virt
                                                            .update(cx, |this, cx| {
                                                                range
                                                                    .map(|idx| {
                                                                        this.render_sidebar_conversation_row(
                                                                            &ids_arc[idx],
                                                                            false,
                                                                            &c_virt,
                                                                            cx,
                                                                        )
                                                                    })
                                                                    .collect::<Vec<_>>()
                                                            })
                                                            .unwrap_or_default()
                                                    },
                                                )
                                                .h(px(list_h))
                                                .w_full(),
                                            )
                                    } else {
                                        div()
                                            .v_flex()
                                            .pl(px(12.))
                                            .gap(px(1.))
                                            .children(unpinned_active[..cap].iter().map(|entry| {
                                                self.render_sidebar_conversation_row(
                                                    &entry.id, false, c, cx,
                                                )
                                            }))
                                    };
                                    group_col = group_col.child(
                                        div()
                                            .v_flex()
                                            .gap(px(1.))
                                            .child(rows_container)
                                            .when(remaining > 0, |col| {
                                                let more_lbl = if is_zh {
                                                    format!("显示更多 ({remaining})")
                                                } else {
                                                    format!("Show {remaining} more")
                                                };
                                                col.child(
                                                    Button::new("sb-show-all-project-threads")
                                                        .ghost()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .justify_start()
                                                        .px(px(8.))
                                                        .w_full()
                                                        .child(
                                                            div()
                                                                .text_size(px(11.5))
                                                                .text_color(rgba(
                                                                    c.foreground_subtlest,
                                                                ))
                                                                .child(more_lbl),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.sidebar
                                                                .show_all_project_threads = true;
                                                            this.notify_sidebar(cx);
                                                        })),
                                                )
                                            }),
                                    );
                                }
                                if !active_drafts.is_empty() {
                                    group_col = group_col.child(
                                        self.render_sidebar_drafts_folder(&active_drafts, c, cx),
                                    );
                                }
                            } else if !external_unpinned.is_empty() {
                                let cap = if self.sidebar.show_all_project_threads {
                                    external_unpinned.len()
                                } else {
                                    24.min(external_unpinned.len())
                                };
                                let remaining = external_unpinned.len().saturating_sub(cap);
                                let ext_rows_container = if sidebar_should_virtualize_thread_rows(cap) {
                                    let items_arc: std::sync::Arc<Vec<projects::ProjectThreadItem>> =
                                        std::sync::Arc::new(
                                            external_unpinned[..cap]
                                                .iter()
                                                .map(|t| (*t).clone())
                                                .collect(),
                                        );
                                    let proj_root_virt = group.root.clone();
                                    let c_virt = *c;
                                    let list_h = ((cap as f32) * 29.0).min(420.0);
                                    let list_id = gpui::SharedString::from(format!(
                                        "sb-ext-virtual-{}",
                                        group.root.to_string_lossy()
                                    ));
                                    let app_virt = cx.entity().downgrade();
                                    div()
                                        .pl(px(12.))
                                        .w_full()
                                        .child(
                                            gpui::uniform_list(
                                                list_id,
                                                items_arc.len(),
                                                move |range, _window, cx| {
                                                    app_virt
                                                        .update(cx, |this, cx| {
                                                            range
                                                                .map(|idx| {
                                                                    this.render_external_project_thread_row(
                                                                        &proj_root_virt,
                                                                        None,
                                                                        &items_arc[idx],
                                                                        false,
                                                                        &c_virt,
                                                                        cx,
                                                                    )
                                                                })
                                                                .collect::<Vec<_>>()
                                                        })
                                                        .unwrap_or_default()
                                                },
                                            )
                                            .h(px(list_h))
                                            .w_full(),
                                        )
                                } else {
                                    div()
                                        .v_flex()
                                        .pl(px(12.))
                                        .gap(px(1.))
                                        .children(external_unpinned[..cap].iter().map(|thread| {
                                            self.render_external_project_thread_row(
                                                &group.root,
                                                None,
                                                thread,
                                                false,
                                                c,
                                                cx,
                                            )
                                        }))
                                };
                                group_col = group_col.child(
                                    div()
                                        .v_flex()
                                        .gap(px(1.))
                                        .child(ext_rows_container)
                                        .when(remaining > 0, |col| {
                                            let more_lbl = if is_zh {
                                                format!("显示更多 ({remaining})")
                                            } else {
                                                format!("Show {remaining} more")
                                            };
                                            col.child(
                                                Button::new(format!(
                                                    "sb-show-more-ext-{}",
                                                    group.root.to_string_lossy()
                                                ))
                                                .ghost()
                                                .xsmall()
                                                .h(px(24.))
                                                .justify_start()
                                                .px(px(8.))
                                                .w_full()
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(rgba(c.foreground_subtlest))
                                                        .child(more_lbl),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.sidebar.show_all_project_threads = true;
                                                    this.notify_sidebar(cx);
                                                })),
                                            )
                                        }),
                                );
                            }
                        }

                        group_col
                    })),
            )
            .children({
                let recents_collapsed = self.project_nav.recents_collapsed;
                let mut external_standalone: Vec<&projects::ProjectThreadItem> =
                    if !active_is_standalone {
                        self.project_nav
                            .standalone_threads
                            .iter()
                            .filter(|t| {
                                !t.pinned
                                    && external_thread_matches_sidebar_filters(
                                        t,
                                        query,
                                        show_archived,
                                        status_filter,
                                        task_filter,
                                        tag_filter,
                                        source_filter,
                                    )
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                if !external_standalone.is_empty() {
                    sort_external_project_threads(&mut external_standalone, sort_mode);
                }
                let recents_count = if active_is_standalone {
                    unpinned_active.len()
                } else {
                    external_standalone.len()
                };
                should_show_recents_section(active_is_standalone, recents_count).then(|| {
                    div()
                        .id("sidebar-recents-section")
                        .v_flex()
                        .gap(px(1.))
                        .pt(px(10.))
                        .child(
                        div()
                            .px_1()
                            .h(px(28.))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("toggle-recents-collapse")
                                    .ghost()
                                    .small()
                                    .h(px(24.))
                                    .px(px(4.))
                                    .rounded(px(6.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .child(
                                                Icon::new(if recents_collapsed {
                                                    Glyph::ChevronRight
                                                } else {
                                                    Glyph::ChevronDown
                                                })
                                                .size(px(12.))
                                                .text_color(rgba(c.foreground_subtle)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_medium()
                                                    .text_color(if active_is_standalone {
                                                        gpui::Hsla::from(rgb(c.text_primary))
                                                    } else {
                                                        gpui::Hsla::from(rgba(c.foreground_subtle))
                                                    })
                                                    .child(self.tr("最近", "Recents")),
                                            )
                                            .when(recents_count > 0, |row| {
                                                row.child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtlest))
                                                        .child(format!("{recents_count}")),
                                                )
                                            }),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_recents_collapse(cx);
                                    })),
                            )
                            .child(
                                Button::new("new-standalone-chat")
                                    .ghost()
                                    .small()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .p_0()
                                    .flex_shrink_0()
                                    .icon(Glyph::Plus)
                                    .tooltip(self.tr(
                                        "新建无项目独立会话",
                                        "New standalone chat (no project)",
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.start_standalone_conversation(cx);
                                    })),
                            ),
                    )
                    .when(!recents_collapsed, |sec| {
                        if active_is_standalone {
                            let mut sec = if unpinned_active.is_empty()
                                && active_drafts.is_empty()
                            {
                                sec.child(
                                    div()
                                        .pl(px(22.))
                                        .py(px(4.))
                                        .text_size(px(12.))
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(self.tr(
                                            "无需绑定目录的独立对话",
                                            "Quick chats without a project",
                                        )),
                                )
                            } else if !unpinned_active.is_empty() {
                                sec.child(
                                    div()
                                        .v_flex()
                                        .pl(px(6.))
                                        .gap(px(1.))
                                        .children(unpinned_active.iter().map(|entry| {
                                            self.render_sidebar_conversation_row(
                                                &entry.id, false, c, cx,
                                            )
                                        })),
                                )
                            } else {
                                sec
                            };
                            if !active_drafts.is_empty() {
                                sec = sec.child(
                                    self.render_sidebar_drafts_folder(&active_drafts, c, cx),
                                );
                            }
                            sec
                        } else if external_standalone.is_empty() {
                            sec.child(
                                div()
                                    .pl(px(22.))
                                    .py(px(4.))
                                    .text_size(px(12.))
                                    .text_color(rgba(c.foreground_subtlest))
                                    .child(self.tr(
                                        "点击 + 发起无项目独立会话",
                                        "Click + for a projectless chat",
                                    )),
                            )
                        } else {
                            sec.child(
                                div()
                                    .v_flex()
                                    .pl(px(6.))
                                    .gap(px(1.))
                                    .children(external_standalone.into_iter().take(24).map(
                                        |thread| {
                                            self.render_external_project_thread_row(
                                                &standalone_root,
                                                None,
                                                thread,
                                                false,
                                                c,
                                                cx,
                                            )
                                        },
                                    )),
                            )
                        }
                    })
                })
            })
            .when(
                self.codex_eco.codex_workspace_unimported > 0
                    && !self.codex_eco.codex_auto_sync_dismissed,
                |list| {
                    let count = self.codex_eco.codex_workspace_unimported;
                    let sync_title = match self.language {
                        Language::Chinese => format!("发现 {count} 条 Codex 会话"),
                        Language::English => format!("{count} Codex sessions found"),
                    };
                    list.child(
                        div()
                            .mx_2()
                            .mt_2()
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(sync_title),
                                    )
                                    .child(
                                        Button::new("sidebar-codex-dismiss")
                                            .ghost()
                                            .xsmall()
                                            .w(px(20.))
                                            .h(px(20.))
                                            .p_0()
                                            .icon(Glyph::X)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.codex_eco.codex_auto_sync_dismissed = true;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("sidebar-codex-sync-now")
                                            .primary()
                                            .xsmall()
                                            .h(px(24.))
                                            .px(px(8.))
                                            .rounded(px(6.))
                                            .disabled(
                                                self.codex_import.codex_import_running
                                                    || self.is_executing,
                                            )
                                            .child(self.tr("导入", "Import"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.sync_current_workspace_codex_sessions(
                                                    window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("sidebar-codex-manage")
                                            .ghost()
                                            .xsmall()
                                            .h(px(24.))
                                            .px(px(8.))
                                            .rounded(px(6.))
                                            .child(self.tr("管理", "Manage"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_codex_import_wizard(window, cx);
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when(
                self.codex_eco.codex_workspace_unimported == 0
                    && !self.codex_eco.codex_auto_sync_dismissed,
                |list| {
                    let suggested_aliases = self.suggested_codex_workspace_aliases();
                    if suggested_aliases.is_empty() {
                        return list;
                    }
                    let alias_count: usize =
                        suggested_aliases.iter().map(|(_, count)| *count).sum();
                    let alias_paths: Vec<PathBuf> = suggested_aliases
                        .iter()
                        .map(|(path, _)| path.clone())
                        .collect();
                    let first_path = suggested_aliases
                        .first()
                        .map(|(path, _)| path.display().to_string())
                        .unwrap_or_default();
                    let path_caption = if suggested_aliases.len() > 1 {
                        format!("{first_path} (+{})", suggested_aliases.len() - 1)
                    } else {
                        first_path
                    };
                    let title = match self.language {
                        Language::Chinese => {
                            format!("发现 {alias_count} 条历史 Codex 会话")
                        }
                        Language::English => {
                            format!("{alias_count} historical Codex sessions")
                        }
                    };
                    list.child(
                        div()
                            .mx_2()
                            .mt_2()
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(title),
                                    )
                                    .child(
                                        Button::new("sidebar-codex-alias-dismiss")
                                            .ghost()
                                            .xsmall()
                                            .w(px(20.))
                                            .h(px(20.))
                                            .p_0()
                                            .icon(Glyph::X)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.codex_eco.codex_auto_sync_dismissed = true;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .truncate()
                                    .child(path_caption),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("sidebar-codex-alias-import")
                                            .primary()
                                            .xsmall()
                                            .h(px(24.))
                                            .px(px(8.))
                                            .rounded(px(6.))
                                            .disabled(
                                                self.codex_import.codex_import_running
                                                    || self.is_executing,
                                            )
                                            .child(self.tr("关联并导入", "Link & Import"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.bind_codex_aliases_and_sync(
                                                    alias_paths.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("sidebar-codex-alias-manage")
                                            .ghost()
                                            .xsmall()
                                            .h(px(24.))
                                            .px(px(8.))
                                            .rounded(px(6.))
                                            .child(self.tr("管理", "Manage"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_codex_import_wizard(window, cx);
                                            })),
                                    ),
                            ),
                    )
                },
            );

        root.child(scroll)
    }

    fn render_sidebar_drafts_folder(
        &self,
        drafts: &[&ConversationItem],
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let expanded = self.sidebar.drafts_folder_expanded;
        let is_zh = self.language == Language::Chinese;
        let label = if is_zh {
            format!("草稿箱 ({})", drafts.len())
        } else {
            format!("Drafts ({})", drafts.len())
        };
        let mut col = div().v_flex().pl(px(12.)).gap(px(1.)).child(
            Button::new("sb-drafts-folder-toggle")
                .ghost()
                .small()
                .h(px(26.))
                .rounded(SIDEBAR_NAV_RADIUS)
                .justify_start()
                .px(px(8.))
                .w_full()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            Icon::new(if expanded {
                                Glyph::ChevronDown
                            } else {
                                Glyph::ChevronRight
                            })
                            .size(px(12.))
                            .text_color(rgba(c.foreground_subtle)),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgba(c.foreground_subtle))
                                .child(label),
                        ),
                )
                .tooltip(self.tr("未发送草稿", "Unsent drafts"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar.drafts_folder_expanded = !this.sidebar.drafts_folder_expanded;
                    this.notify_sidebar(cx);
                })),
        );
        if expanded {
            col = col.children(
                drafts
                    .iter()
                    .map(|entry| self.render_sidebar_conversation_row(&entry.id, false, c, cx)),
            );
        }
        col
    }

    fn render_external_project_thread_row(
        &self,
        project_root: &std::path::Path,
        project_badge: Option<&str>,
        thread: &projects::ProjectThreadItem,
        in_pinned_section: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let r = project_root.to_path_buf();
        let tid = thread.id.clone();
        let pop_tid = thread.id.clone();
        let pop_lbl = self.tr("独立窗口监控", "Pop out live window");
        let is_zh_row = self.language == Language::Chinese;
        let created_badge = sidebar_source_badge(thread.initiator, is_zh_row);
        let provenance_line = if thread.is_draft_only {
            if is_zh_row {
                "状态：未发送草稿".to_string()
            } else {
                "Status: Unsent draft".to_string()
            }
        } else {
            sidebar_initiator_tooltip_line(
                thread.initiator,
                thread.initiator_label.as_deref(),
                is_zh_row,
            )
        };
        let created_tooltip = format!("{}\n{}", thread.title, provenance_line);
        let id_prefix = if in_pinned_section {
            "pin-ext-thread"
        } else {
            "proj-thread"
        };
        let display_title = cnx_protocol::clean_session_title_text(&thread.title, 48);
        let clean_title = if display_title.is_empty() {
            thread.title.clone()
        } else {
            display_title
        };
        let is_split = self.aux_ui.split_session_id.as_deref() == Some(pop_tid.as_str());
        let split_tid = pop_tid.clone();

        div()
            .h_flex()
            .items_center()
            .gap(px(2.))
            .w_full()
            .child(
                div().flex_1().min_w_0().child(
                    Button::new(format!(
                        "{id_prefix}-{}-{}",
                        project_root.to_string_lossy(),
                        thread.id
                    ))
                    .ghost()
                    .small()
                    .h(px(28.))
                    .rounded(SIDEBAR_NAV_RADIUS)
                    .justify_start()
                    .px(px(8.))
                    .w_full()
                    .child(
                        div()
                            .w_full()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .when(thread.needs_approval, |row| {
                                row.child(
                                    Icon::new(Glyph::Hand)
                                        .size(px(13.))
                                        .text_color(rgb(c.workflow_active))
                                        .flex_shrink_0(),
                                )
                            })
                            .when(!thread.needs_approval && thread.running, |row| {
                                row.child(
                                    Icon::new(Glyph::Loader)
                                        .size(px(13.))
                                        .text_color(rgb(c.accent_green))
                                        .flex_shrink_0(),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(clean_title),
                            )
                            .when(thread.has_worktree, |row| {
                                row.child(
                                    div()
                                        .px(px(4.))
                                        .rounded(px(4.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(10.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child("WT"),
                                )
                            })
                            .when_some(created_badge, |row, badge| {
                                row.child(
                                    div()
                                        .px(px(4.))
                                        .rounded(px(4.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(10.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(badge.to_string()),
                                )
                            })
                            .when_some(project_badge, |row, badge| {
                                row.child(
                                    div()
                                        .max_w(px(72.))
                                        .truncate()
                                        .px(px(4.))
                                        .rounded(px(4.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(10.))
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(badge.to_string()),
                                )
                            }),
                    )
                    .tooltip(created_tooltip)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_project_thread(r.clone(), Some(tid.clone()), false, false, cx);
                    })),
                ),
            )
            .child({
                let app = cx.entity().downgrade();
                let open_lbl = self.tr("打开对话", "Open thread");
                let split_lbl = self.tr("分屏并排打开", "Open in Split Pane");
                let pin_lbl = if thread.pinned {
                    self.tr("取消置顶", "Unpin")
                } else {
                    self.tr("置顶会话", "Pin")
                };
                let rename_lbl = self.tr("重命名", "Rename");
                let fork_lbl = self.tr("分叉会话", "Fork");
                let archive_lbl = if thread.archived {
                    self.tr("取消归档", "Unarchive")
                } else {
                    self.tr("归档", "Archive")
                };
                let delete_lbl = self.tr("删除会话…", "Delete…");
                let danger_fg = c.workflow_error;
                let r_open = project_root.to_path_buf();
                let tid_open = pop_tid.clone();
                Button::new(format!(
                    "{id_prefix}-menu-{}-{}",
                    project_root.to_string_lossy(),
                    pop_tid
                ))
                .ghost()
                .small()
                .w(px(24.))
                .h(px(24.))
                .p_0()
                .flex_shrink_0()
                .icon(Glyph::Ellipsis)
                .selected(is_split)
                .accessibility_label(self.tr("会话操作", "Session actions"))
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let app_open = app.clone();
                    let app_split = app.clone();
                    let app_pop = app.clone();
                    let app_pin = app.clone();
                    let app_ren = app.clone();
                    let app_fork = app.clone();
                    let app_arch = app.clone();
                    let app_del = app.clone();
                    let r_target = r_open.clone();
                    let r_ren = r_open.clone();
                    let r_fork = r_open.clone();
                    let tid_target = tid_open.clone();
                    let pin_tid = tid_open.clone();
                    let ren_tid = tid_open.clone();
                    let fork_tid = tid_open.clone();
                    let arch_tid = tid_open.clone();
                    let del_tid = tid_open.clone();
                    let split_target = split_tid.clone();
                    let pop_target = pop_tid.clone();
                    menu.item(PopupMenuItem::new(open_lbl).on_click(move |_, _, cx| {
                        let _ = app_open.update(cx, |this, cx| {
                            this.open_project_thread(
                                r_target.clone(),
                                Some(tid_target.clone()),
                                false,
                                false,
                                cx,
                            );
                        });
                    }))
                    .item(PopupMenuItem::new(split_lbl).checked(is_split).on_click(
                        move |_, _, cx| {
                            let _ = app_split.update(cx, |this, cx| {
                                this.toggle_split_pane_session(split_target.clone(), cx);
                            });
                        },
                    ))
                    .item(PopupMenuItem::new(pop_lbl).on_click(move |_, _, cx| {
                        let _ = app_pop.update(cx, |this, cx| {
                            this.popout_session_live(pop_target.clone(), cx);
                        });
                    }))
                    .separator()
                    .item(PopupMenuItem::new(pin_lbl).on_click(move |_, _, cx| {
                        let _ = app_pin.update(cx, |this, cx| {
                            this.toggle_pin_conversation(&pin_tid, cx);
                        });
                    }))
                    .item(
                        PopupMenuItem::new(rename_lbl).on_click(move |_, window, cx| {
                            let _ = app_ren.update(cx, |this, cx| {
                                this.open_project_thread(
                                    r_ren.clone(),
                                    Some(ren_tid.clone()),
                                    false,
                                    false,
                                    cx,
                                );
                                this.start_rename_conversation(&ren_tid, window, cx);
                            });
                        }),
                    )
                    .item(PopupMenuItem::new(fork_lbl).on_click(move |_, window, cx| {
                        let _ = app_fork.update(cx, |this, cx| {
                            this.open_project_thread(
                                r_fork.clone(),
                                Some(fork_tid.clone()),
                                false,
                                false,
                                cx,
                            );
                            this.fork_conversation(&fork_tid, window, cx);
                        });
                    }))
                    .item(PopupMenuItem::new(archive_lbl).on_click(move |_, _, cx| {
                        let _ = app_arch.update(cx, |this, cx| {
                            this.toggle_archive_conversation(&arch_tid, cx);
                        });
                    }))
                    .separator()
                    .item(
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .text_color(rgb(danger_fg))
                                .child(
                                    Icon::new(Glyph::Trash)
                                        .size(px(13.))
                                        .text_color(rgb(danger_fg)),
                                )
                                .child(delete_lbl.to_string())
                        })
                        .on_click(move |_, window, cx| {
                            let _ = app_del.update(cx, |this, cx| {
                                this.delete_conversation(&del_tid, window, cx);
                            });
                        }),
                    )
                })
            })
    }

    fn render_sidebar_conversation_row(
        &self,
        entry_id: &str,
        in_pinned_section: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.conversations.iter().find(|e| e.id == entry_id) else {
            return div().into_any_element();
        };
        let id = entry.id.clone();
        let batch_id = entry.id.clone();
        let pin_id = entry.id.clone();
        let rename_id = entry.id.clone();
        let tag_id = entry.id.clone();
        let tag_commit_id = entry.id.clone();
        let fork_id = entry.id.clone();
        let archive_id = entry.id.clone();
        let delete_id = entry.id.clone();
        let app = cx.entity().downgrade();
        let row_tags = self
            .preferences
            .session_tags
            .get(&entry.id)
            .cloned()
            .unwrap_or_default();
        let is_tagging = self.sidebar.tag_editor_session_id.as_deref() == Some(entry.id.as_str());
        let is_batch_selected = self.sidebar.sidebar_selected_ids.contains(&entry.id);
        let tag_label = self.tr("标签", "Tags");
        let (row_pinned, row_archived, row_worktree) = if entry.id == self.session.id {
            (
                self.session.pinned,
                self.session.archived,
                self.session.worktree_branch.is_some(),
            )
        } else if let Some(s) = self.session_history.get(&entry.id) {
            (s.pinned, s.archived, s.worktree_branch.is_some())
        } else if let Some(sum) = self.session_summaries.get(&entry.id) {
            (sum.pinned, sum.archived, sum.worktree_branch.is_some())
        } else {
            (false, false, false)
        };
        let is_renaming = self.sidebar.renaming_session_id.as_deref() == Some(entry.id.as_str());
        let pin_label = if row_pinned {
            self.tr("取消置顶", "Unpin")
        } else {
            self.tr("置顶会话", "Pin thread")
        };
        let rename_label = self.tr("重命名", "Rename");
        let fork_label = self.tr("分叉会话", "Fork session");
        let archive_label = if row_archived {
            self.tr("取消归档", "Unarchive")
        } else {
            self.tr("归档", "Archive")
        };
        let move_sid = entry.id.clone();
        let is_zh = self.language == Language::Chinese;
        let mut move_name_counts: HashMap<&str, usize> =
            HashMap::with_capacity(self.project_nav.project_tree_groups.len());
        for g in &self.project_nav.project_tree_groups {
            *move_name_counts.entry(g.name.as_str()).or_insert(0) += 1;
        }
        let move_targets: Vec<(PathBuf, String)> = self
            .project_nav
            .project_tree_groups
            .iter()
            .filter(|g| g.exists_on_disk && g.root != self.workspace_dir)
            .take(6)
            .map(|g| {
                let dup = move_name_counts.get(g.name.as_str()).copied().unwrap_or(0) > 1;
                (
                    g.root.clone(),
                    disambiguated_project_label(&g.name, &g.root, dup),
                )
            })
            .collect();
        let delete_label = self.tr("删除会话…", "Delete session…");
        let is_confirming_delete =
            self.overlay_ui.confirm_delete_session_id.as_deref() == Some(entry.id.as_str());
        let danger_fg = c.workflow_error;
        let row_executing = self.is_session_executing(&entry.id);
        let row_needs_approval = self.session_needs_approval(&entry.id);
        let row_unread = self.unread_completed_sessions.contains(&entry.id)
            || self
                .auto_state
                .automation_inbox
                .iter()
                .any(|i| !i.archived && i.unread && i.session_id == entry.id);
        let row_queued = self.follow_up_queues.get(&entry.id).map_or(0, Vec::len)
            + self.task_states.get(&entry.id).map_or(0, |s| s.queue.len());
        let row_has_error = self
            .task_states
            .get(&entry.id)
            .and_then(|s| s.error.as_deref())
            .is_some_and(|e| {
                crate::workbench::run_notice::parse_iteration_limit_error(e).is_none()
            });
        let row_has_draft = !entry.is_active
            && self
                .draft_state
                .drafts
                .get(&entry.id)
                .is_some_and(|d| !d.trim().is_empty());
        let (row_initiator, row_initiator_label, row_is_draft_only) =
            self.sidebar_session_source_meta(&entry.id);
        let row_source_badge = sidebar_source_badge(row_initiator, is_zh);
        let provenance_line = if row_is_draft_only {
            if is_zh {
                "状态：未发送草稿".to_string()
            } else {
                "Status: Unsent draft".to_string()
            }
        } else {
            sidebar_initiator_tooltip_line(row_initiator, row_initiator_label.as_deref(), is_zh)
        };
        let created_tooltip = format!("{}\n{}", entry.title, provenance_line);
        if is_renaming {
            return div()
                .w_full()
                .pb(px(1.))
                .h_flex()
                .items_center()
                .gap(px(4.))
                .px(px(4.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.sidebar.rename_session_input).h(px(28.))),
                )
                .child(
                    icon_button(
                        format!("rename-save-{}", entry.id),
                        self.tr("保存名称", "Save title"),
                        Glyph::Check,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.commit_rename_conversation(cx);
                    })),
                )
                .child(
                    icon_button(
                        format!("rename-cancel-{}", entry.id),
                        self.tr("取消", "Cancel"),
                        Glyph::X,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar.renaming_session_id = None;
                        this.notify_sidebar(cx);
                    })),
                )
                .into_any_element();
        }
        div()
            .w_full()
            .v_flex()
            .gap(px(1.))
            .child(
                div()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .gap(px(2.))
                    .when(self.sidebar.sidebar_batch_mode, |row| {
                        row.child(
                            Button::new(format!("batch-sel-{}", entry.id))
                                .ghost()
                                .xsmall()
                                .w(px(20.))
                                .h(px(20.))
                                .p_0()
                                .selected(is_batch_selected)
                                .child(if is_batch_selected { "☑" } else { "☐" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_sidebar_selected(batch_id.clone(), cx);
                                })),
                        )
                    })
                    .child(
                        Button::new(format!("history-{}", entry.id))
                            .ghost()
                            .small()
                            .h(SIDEBAR_HISTORY_ROW_HEIGHT)
                            .rounded(SIDEBAR_NAV_RADIUS)
                            .justify_start()
                            .px(px(8.))
                            .selected(
                                entry.is_active
                                    && self.sidebar.selected_nav == "chat"
                                    && !self.settings_ui.show_settings,
                            )
                            .toggled(
                                entry.is_active
                                    && self.sidebar.selected_nav == "chat"
                                    && !self.settings_ui.show_settings,
                            )
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .w_full()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(row_needs_approval, |row| {
                                        row.child(
                                            Icon::new(Glyph::Hand)
                                                .size(px(13.))
                                                .flex_shrink_0()
                                                .text_color(rgb(c.workflow_active)),
                                        )
                                    })
                                    .when(!row_needs_approval && row_executing, |row| {
                                        row.child(
                                            Icon::new(Glyph::Loader)
                                                .size(px(13.))
                                                .flex_shrink_0()
                                                .text_color(rgba(c.foreground_subtle)),
                                        )
                                    })
                                    .when(
                                        !row_needs_approval && !row_executing && row_unread,
                                        |row| {
                                            row.child(
                                                div()
                                                    .size(px(6.5))
                                                    .flex_shrink_0()
                                                    .rounded_full()
                                                    .bg(rgb(c.accent_green)),
                                            )
                                        },
                                    )
                                    .when(
                                        !row_needs_approval
                                            && !row_executing
                                            && !row_unread
                                            && row_has_error,
                                        |row| {
                                            row.child(
                                                div()
                                                    .size(px(6.5))
                                                    .flex_shrink_0()
                                                    .rounded_full()
                                                    .bg(rgb(c.workflow_error)),
                                            )
                                        },
                                    )
                                    .when(row_pinned && !in_pinned_section, |row| {
                                        row.child(
                                            Icon::new(Glyph::Sparkles)
                                                .size(px(11.5))
                                                .flex_shrink_0()
                                                .text_color(rgb(c.link)),
                                        )
                                    })
                                    .child({
                                        let display_title = cnx_protocol::clean_session_title_text(
                                            &entry.title,
                                            48,
                                        );
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(13.5))
                                            .child(if display_title.is_empty() {
                                                entry.title.clone()
                                            } else {
                                                display_title
                                            })
                                    })
                                    .when_some(row_source_badge, |row, badge| {
                                        row.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(badge.to_string()),
                                        )
                                    })
                                    .when(row_has_draft, |row| {
                                        row.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgb(c.workflow_active))
                                                .child(self.tr("草稿", "Draft")),
                                        )
                                    })
                                    .when(row_worktree, |row| {
                                        row.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child("WT"),
                                        )
                                    })
                                    .when(row_queued > 0, |row| {
                                        row.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgb(c.link))
                                                .child(format!("Q:{row_queued}")),
                                        )
                                    }),
                            )
                            .accessibility_label(entry.title.clone())
                            .tooltip(created_tooltip)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_conversation(&id, window, cx)
                            })),
                    )
                    .child(
                        Button::new(format!("history-menu-{}", entry.id))
                            .ghost()
                            .small()
                            .h(px(24.))
                            .w(px(24.))
                            .p_0()
                            .flex_shrink_0()
                            .icon(Glyph::Ellipsis)
                            .disabled(row_executing)
                            .accessibility_label(self.tr("会话操作", "Session actions"))
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                let pin_app = app.clone();
                                let rename_app = app.clone();
                                let tag_app = app.clone();
                                let fork_app = app.clone();
                                let archive_app = app.clone();
                                let del_app = app.clone();
                                let pin_target = pin_id.clone();
                                let rename_target = rename_id.clone();
                                let tag_target = tag_id.clone();
                                let fork_target = fork_id.clone();
                                let archive_target = archive_id.clone();
                                let del_target = delete_id.clone();
                                let mut menu = menu
                                    .item(PopupMenuItem::new(pin_label).on_click(
                                        move |_, _, cx| {
                                            let _ = pin_app.update(cx, |this, cx| {
                                                this.toggle_pin_conversation(&pin_target, cx);
                                            });
                                        },
                                    ))
                                    .item(PopupMenuItem::new(rename_label).on_click(
                                        move |_, window, cx| {
                                            let _ = rename_app.update(cx, |this, cx| {
                                                this.start_rename_conversation(
                                                    &rename_target,
                                                    window,
                                                    cx,
                                                );
                                            });
                                        },
                                    ))
                                    .item(PopupMenuItem::new(tag_label).on_click(
                                        move |_, window, cx| {
                                            let _ = tag_app.update(cx, |this, cx| {
                                                this.open_tag_editor_for_session(
                                                    tag_target.clone(),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        },
                                    ))
                                    .item(PopupMenuItem::new(fork_label).on_click({
                                        let fork_app_plain = fork_app.clone();
                                        let fork_target_plain = fork_target.clone();
                                        move |_, window, cx| {
                                            let _ = fork_app_plain.update(cx, |this, cx| {
                                                this.fork_conversation(
                                                    &fork_target_plain,
                                                    window,
                                                    cx,
                                                );
                                            });
                                        }
                                    }))
                                    .item(
                                        PopupMenuItem::new(if is_zh {
                                            "分叉到独立 Worktree"
                                        } else {
                                            "Fork into new worktree"
                                        })
                                        .on_click(
                                            move |_, window, cx| {
                                                let _ = fork_app.update(cx, |this, cx| {
                                                    this.fork_conversation_into_worktree(
                                                        &fork_target,
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            },
                                        ),
                                    );
                                if !move_targets.is_empty() {
                                    menu = menu.separator();
                                    for (proj_root, proj_name) in &move_targets {
                                        let move_app = app.clone();
                                        let sid_move = move_sid.clone();
                                        let dst_root = proj_root.clone();
                                        let move_lbl = if is_zh {
                                            format!("移入项目：{proj_name}")
                                        } else {
                                            format!("Move to {proj_name}")
                                        };
                                        menu = menu.item(PopupMenuItem::new(move_lbl).on_click(
                                            move |_, _, cx| {
                                                let _ = move_app.update(cx, |this, cx| {
                                                    this.move_session_to_project_action(
                                                        sid_move.clone(),
                                                        dst_root.clone(),
                                                        cx,
                                                    );
                                                });
                                            },
                                        ));
                                    }
                                    menu = menu.separator();
                                }
                                menu.item(PopupMenuItem::new(archive_label).on_click(
                                    move |_, _, cx| {
                                        let _ = archive_app.update(cx, |this, cx| {
                                            this.toggle_archive_conversation(&archive_target, cx);
                                        });
                                    },
                                ))
                                .separator()
                                .item(
                                    PopupMenuItem::element(move |_, _| {
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .text_color(rgb(danger_fg))
                                            .child(
                                                Icon::new(Glyph::Trash)
                                                    .size(px(13.))
                                                    .text_color(rgb(danger_fg)),
                                            )
                                            .child(delete_label.to_string())
                                    })
                                    .on_click(
                                        move |_, _window, cx| {
                                            let _ = del_app.update(cx, |this, cx| {
                                                this.overlay_ui.confirm_delete_session_id =
                                                    Some(del_target.clone());
                                                this.notify_domains(
                                                    crate::ui_state::DOMAIN_SIDEBAR,
                                                    cx,
                                                );
                                                cx.notify();
                                            });
                                        },
                                    ),
                                )
                            }),
                    ),
            )
            .when(is_confirming_delete, |col| {
                let confirm_sid = entry.id.clone();
                col.child(
                    div()
                        .ml(px(8.))
                        .mr(px(4.))
                        .mt(px(2.))
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(rgba(c.destructive_border))
                        .bg(rgba(c.destructive_surface))
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_medium()
                                .text_color(rgb(c.workflow_error))
                                .child(self.tr("确认永久删除该会话？", "Delete this session?")),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new(format!("cancel-del-sess-{}", entry.id))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("取消", "Cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.overlay_ui.confirm_delete_session_id = None;
                                            this.notify_domains(
                                                crate::ui_state::DOMAIN_SIDEBAR,
                                                cx,
                                            );
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new(format!("confirm-del-sess-{}", entry.id))
                                        .danger()
                                        .xsmall()
                                        .child(self.tr("确认删除", "Delete"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.overlay_ui.confirm_delete_session_id = None;
                                            this.delete_conversation(&confirm_sid, window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!row_tags.is_empty(), |col| {
                let sid = entry.id.clone();
                col.child(div().pl(px(8.)).h_flex().flex_wrap().gap(px(2.)).children(
                    row_tags.into_iter().map(|tg| {
                        let s = sid.clone();
                        let t = tg.clone();
                        Button::new(format!("row-tag-{s}-{tg}"))
                            .ghost()
                            .xsmall()
                            .h(px(16.))
                            .px(px(4.))
                            .tooltip(self.tr("点击移除标签", "Click to remove tag"))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(c.link))
                                    .child(format!("#{tg} ×")),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_session_tag(&s, &t, cx);
                            }))
                    }),
                ))
            })
            .when(is_tagging, |col| {
                col.child(
                    div()
                        .px(px(4.))
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.sidebar.tag_input).h(px(24.))),
                        )
                        .child(
                            Button::new(format!("tag-add-{}", entry.id))
                                .outline()
                                .xsmall()
                                .child(self.tr("添加", "Add"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.add_tag_from_input(&tag_commit_id, window, cx);
                                })),
                        )
                        .child(
                            icon_button(
                                format!("tag-close-{}", entry.id),
                                self.tr("关闭", "Close"),
                                Glyph::X,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar.tag_editor_session_id = None;
                                this.notify_sidebar(cx);
                            })),
                        ),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        desktop_state::SidebarSortMode, disambiguated_project_label,
        external_thread_matches_sidebar_filters, projects::ProjectThreadItem,
        sort_external_project_threads, summarize_active_sidebar_filters, SidebarStatusFilter,
        TaskFilter,
    };
    use std::path::Path;

    fn sample_thread(
        id: &str,
        title: &str,
        created_at: i64,
        updated_at: i64,
        pinned: bool,
        archived: bool,
        running: bool,
    ) -> ProjectThreadItem {
        ProjectThreadItem {
            id: id.into(),
            title: title.into(),
            created_at,
            updated_at,
            pinned,
            archived,
            running,
            needs_approval: false,
            has_worktree: false,
            has_changes: false,
            has_errors: false,
            has_goal: false,
            unread: false,
            tags: Vec::new(),
            initiator: cnx_protocol::SessionInitiator::User,
            initiator_label: None,
            is_draft_only: false,
        }
    }

    #[test]
    fn external_thread_filters_respect_archive_query_status_and_task_scope() {
        let active_run = sample_thread("t1", "Fix sidebar layout", 10, 50, false, false, true);
        let archived_pin = sample_thread("t2", "Legacy pinned", 5, 20, true, true, false);

        assert!(external_thread_matches_sidebar_filters(
            &active_run,
            "",
            false,
            SidebarStatusFilter::All,
            TaskFilter::All,
            None,
            cnx_protocol::SidebarSourceFilter::All
        ));
        assert!(external_thread_matches_sidebar_filters(
            &active_run,
            "sidebar",
            false,
            SidebarStatusFilter::Running,
            TaskFilter::All,
            None,
            cnx_protocol::SidebarSourceFilter::All
        ));
        assert!(!external_thread_matches_sidebar_filters(
            &active_run,
            "",
            false,
            SidebarStatusFilter::Pinned,
            TaskFilter::All,
            None,
            cnx_protocol::SidebarSourceFilter::All
        ));
        let mut changed = sample_thread("t3", "Changed", 1, 1, false, false, false);
        changed.has_changes = true;
        changed.has_errors = true;
        changed.has_goal = true;
        changed.unread = true;
        changed.tags = vec!["release".into()];
        assert!(external_thread_matches_sidebar_filters(
            &changed,
            "",
            false,
            SidebarStatusFilter::All,
            TaskFilter::WithChanges,
            None,
            cnx_protocol::SidebarSourceFilter::All
        ));
        assert!(external_thread_matches_sidebar_filters(
            &changed,
            "",
            false,
            SidebarStatusFilter::All,
            TaskFilter::WithGoal,
            Some("release"),
            cnx_protocol::SidebarSourceFilter::All
        ));
        assert!(external_thread_matches_sidebar_filters(
            &changed,
            "",
            false,
            SidebarStatusFilter::Unread,
            TaskFilter::WithErrors,
            None,
            cnx_protocol::SidebarSourceFilter::All
        ));
        assert!(!external_thread_matches_sidebar_filters(
            &active_run,
            "",
            false,
            SidebarStatusFilter::All,
            TaskFilter::WithChanges,
            None,
            cnx_protocol::SidebarSourceFilter::All
        ));
        assert!(!external_thread_matches_sidebar_filters(
            &active_run,
            "",
            false,
            SidebarStatusFilter::All,
            TaskFilter::All,
            Some("release"),
            cnx_protocol::SidebarSourceFilter::All
        ));

        assert!(!external_thread_matches_sidebar_filters(
            &archived_pin,
            "",
            false,
            SidebarStatusFilter::All,
            TaskFilter::All,
            None,
            cnx_protocol::SidebarSourceFilter::All
        ));
        assert!(external_thread_matches_sidebar_filters(
            &archived_pin,
            "",
            true,
            SidebarStatusFilter::Pinned,
            TaskFilter::All,
            None,
            cnx_protocol::SidebarSourceFilter::All
        ));
    }

    #[test]
    fn sort_external_project_threads_orders_by_recent_created_and_title() {
        let a = sample_thread("a", "Zebra refactor", 300, 100, false, false, false);
        let b = sample_thread("b", "Alpha audit", 100, 500, false, false, false);
        let c = sample_thread("c", "Mid task", 200, 300, false, false, false);

        let mut list = vec![&a, &b, &c];
        sort_external_project_threads(&mut list, SidebarSortMode::Recent);
        assert_eq!(
            list.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["b", "c", "a"]
        );

        sort_external_project_threads(&mut list, SidebarSortMode::Created);
        assert_eq!(
            list.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["a", "c", "b"]
        );

        sort_external_project_threads(&mut list, SidebarSortMode::Title);
        assert_eq!(
            list.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["b", "c", "a"]
        );
    }

    #[test]
    fn filter_summary_is_none_by_default_and_concise_when_active() {
        assert_eq!(
            summarize_active_sidebar_filters(
                SidebarStatusFilter::All,
                TaskFilter::All,
                cnx_protocol::SidebarSourceFilter::All,
                None,
                false,
                4,
                true
            ),
            None
        );
        assert_eq!(
            summarize_active_sidebar_filters(
                SidebarStatusFilter::NeedsApproval,
                TaskFilter::WithChanges,
                cnx_protocol::SidebarSourceFilter::All,
                Some("ui"),
                true,
                3,
                true
            )
            .as_deref(),
            Some("待审批 · 有变更 · #ui · 含已归档(3)")
        );
    }

    #[test]
    fn source_filters_distinguish_user_agent_auto_and_drafts() {
        use super::{is_active_draft_fold_entry, source_filter_matches};
        use cnx_protocol::{SessionInitiator, SidebarSourceFilter};
        assert!(source_filter_matches(
            SidebarSourceFilter::All,
            SessionInitiator::Imported,
            false
        ));
        assert!(source_filter_matches(
            SidebarSourceFilter::UserOnly,
            SessionInitiator::User,
            false
        ));
        assert!(!source_filter_matches(
            SidebarSourceFilter::UserOnly,
            SessionInitiator::Automation,
            false
        ));
        for initiator in [
            SessionInitiator::Automation,
            SessionInitiator::AgentDelegated,
        ] {
            assert!(source_filter_matches(
                SidebarSourceFilter::AgentAndAuto,
                initiator,
                false
            ));
        }
        assert!(!source_filter_matches(
            SidebarSourceFilter::AgentAndAuto,
            SessionInitiator::User,
            true
        ));
        assert!(source_filter_matches(
            SidebarSourceFilter::DraftsOnly,
            SessionInitiator::User,
            true
        ));
        assert!(!source_filter_matches(
            SidebarSourceFilter::DraftsOnly,
            SessionInitiator::User,
            false
        ));
        assert!(is_active_draft_fold_entry(true, true, false, false));
        assert!(!is_active_draft_fold_entry(false, true, false, false));
        assert!(!is_active_draft_fold_entry(true, false, false, false));
        assert!(!is_active_draft_fold_entry(true, true, true, false));
        assert!(!is_active_draft_fold_entry(true, true, false, true));
        assert_eq!(
            super::sidebar_source_badge(SessionInitiator::Automation, true),
            Some("自动")
        );
        assert_eq!(
            super::sidebar_source_badge(SessionInitiator::AgentDelegated, false),
            Some("Agent")
        );
        assert_eq!(
            super::sidebar_source_badge(SessionInitiator::Imported, true),
            Some("导入")
        );
        assert_eq!(
            super::sidebar_initiator_tooltip_line(
                SessionInitiator::Automation,
                Some("Nightly"),
                true
            ),
            "创建方式：定时自动化（Nightly）"
        );
        assert_eq!(
            super::sidebar_initiator_tooltip_line(
                SessionInitiator::AgentDelegated,
                Some("CLI"),
                false
            ),
            "Created by: Agent delegation (CLI)"
        );
    }

    #[test]
    fn filter_summary_includes_source_filter_label() {
        assert_eq!(
            summarize_active_sidebar_filters(
                SidebarStatusFilter::All,
                TaskFilter::All,
                cnx_protocol::SidebarSourceFilter::AgentAndAuto,
                None,
                false,
                0,
                true
            )
            .as_deref(),
            Some("Agent 代办与自动")
        );
        assert_eq!(
            summarize_active_sidebar_filters(
                SidebarStatusFilter::All,
                TaskFilter::All,
                cnx_protocol::SidebarSourceFilter::DraftsOnly,
                None,
                false,
                0,
                false
            )
            .as_deref(),
            Some("Unsent drafts")
        );
    }

    #[test]
    fn disambiguates_duplicate_project_folder_names_cleanly() {
        assert_eq!(
            disambiguated_project_label("app", Path::new("/Users/dev/work/app"), false),
            "app"
        );
        assert_eq!(
            disambiguated_project_label("app", Path::new("/Users/dev/work/app"), true),
            "app (work)"
        );
    }

    #[test]
    fn recents_section_hides_when_inactive_and_empty() {
        assert!(!super::should_show_recents_section(false, 0));
        assert!(super::should_show_recents_section(false, 2));
        assert!(super::should_show_recents_section(true, 0));
    }

    #[test]
    fn sidebar_thread_virtualization_activates_above_threshold() {
        assert!(!super::sidebar_should_virtualize_thread_rows(12));
        assert!(!super::sidebar_should_virtualize_thread_rows(32));
        assert!(super::sidebar_should_virtualize_thread_rows(33));
        assert!(super::sidebar_should_virtualize_thread_rows(1000));
    }
}
