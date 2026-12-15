use super::*;

impl PiDesktopApp {
    pub(crate) fn sidebar(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query_raw = self.sidebar.search_input.read(cx).value();
        let query = if query_raw.is_empty() {
            String::new()
        } else {
            query_raw.to_lowercase()
        };
        let sidebar_sig = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            query.hash(&mut hasher);
            self.sidebar.task_filter.hash(&mut hasher);
            self.sidebar.show_archived_sessions.hash(&mut hasher);
            self.sidebar.sidebar_status_filter.hash(&mut hasher);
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

        let cached_hit = self.caches.sidebar_list_cache.borrow().as_ref().and_then(
            |(sig, cached_archived, cached_indices)| {
                (*sig == sidebar_sig)
                    .then(|| (*cached_archived, std::sync::Arc::clone(cached_indices)))
            },
        );
        let (archived_count, visible_indices) = if let Some(hit) = cached_hit {
            hit
        } else {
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
                if (has_history || running)
                    && (!is_archived || self.sidebar.show_archived_sessions)
                    && (query.is_empty() || contains_ignore_case(&entry.title, &query))
                    && filter_match
                    && match self.sidebar.sidebar_status_filter {
                        SidebarStatusFilter::All => true,
                        SidebarStatusFilter::Running => running,
                        SidebarStatusFilter::NeedsApproval => {
                            self.session_needs_approval(&entry.id)
                        }
                        SidebarStatusFilter::Unread => {
                            self.unread_completed_sessions.contains(&entry.id)
                                || self
                                    .auto_state
                                    .automation_inbox
                                    .iter()
                                    .any(|i| !i.archived && i.unread && i.session_id == entry.id)
                        }
                        SidebarStatusFilter::Pinned => session
                            .map_or_else(|| summary.is_some_and(|sum| sum.pinned), |s| s.pinned),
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
        };
        let visible_conversations: Vec<_> = visible_indices
            .iter()
            .filter_map(|&idx| self.conversations.get(idx))
            .collect();
        let skills_active =
            self.sidebar.selected_nav == "skills" && !self.settings_ui.show_settings;
        let automations_active =
            self.sidebar.selected_nav == "automations" && !self.settings_ui.show_settings;
        div()
            .id("workbench-sidebar")
            .v_flex()
            .w(crate::ui_primitives::effective_sidebar_width_px(
                self.preferences.sidebar_width_px,
            ))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(c.sidebar_bg))
            // The 56px top strip matches the desktop drag/title clearance.
            // On macOS: traffic lights take ~96px, followed by sidebar toggle, back, and forward.
            .child(
                div()
                    .id("sidebar-titlebar-drag")
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .pt(px(10.))
                    .h(px(56.))
                    .pl(px(if cfg!(target_os = "macos") { 96. } else { 16. }))
                    .pr_2()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                icon_button(
                                    "sidebar-hide",
                                    self.tr("收起侧栏", "Hide sidebar"),
                                    Glyph::PanelLeftClose,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.sidebar.sidebar_visible = false;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                Button::new("sidebar-nav-back")
                                    .ghost()
                                    .small()
                                    .h(px(28.))
                                    .w(px(28.))
                                    .p_0()
                                    .icon(Glyph::ArrowLeft)
                                    .tooltip(self.tr("返回", "Back"))
                                    .disabled(self.overlay_ui.nav_back_stack.is_empty())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate_back(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("sidebar-nav-forward")
                                    .ghost()
                                    .small()
                                    .h(px(28.))
                                    .w(px(28.))
                                    .p_0()
                                    .icon(Glyph::ArrowRight)
                                    .tooltip(self.tr("前进", "Forward"))
                                    .disabled(self.overlay_ui.nav_forward_stack.is_empty())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate_forward(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                icon_button(
                                    "toggle-search",
                                    self.tr("搜索 (⌘K)", "Search (⌘K)"),
                                    Glyph::Search,
                                )
                                .selected(self.sidebar.search_open)
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.sidebar.search_open = !this.sidebar.search_open;
                                        if this.sidebar.search_open {
                                            this.sidebar
                                                .search_input
                                                .read(cx)
                                                .focus_handle(cx)
                                                .focus(window, cx);
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child({
                                let activity_badge = self.pending_activity_badge_count();
                                let activity_active = self.sidebar.selected_nav == "activity"
                                    && !self.settings_ui.show_settings;
                                div()
                                    .relative()
                                    .child(
                                        icon_button(
                                            "sidebar-activity-bell",
                                            if activity_badge > 0 {
                                                format!(
                                                    "{} ({activity_badge})",
                                                    self.tr("待办与动态", "Activity")
                                                )
                                            } else {
                                                self.tr("待办与动态", "Activity").into()
                                            },
                                            Glyph::Bell,
                                        )
                                        .selected(activity_active)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.sidebar.selected_nav =
                                                    if this.sidebar.selected_nav == "activity" {
                                                        "chat"
                                                    } else {
                                                        "activity"
                                                    };
                                                this.settings_ui.show_settings = false;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .when(activity_badge > 0, |wrap| {
                                        wrap.child(
                                            div()
                                                .absolute()
                                                .right(px(1.))
                                                .top(px(1.))
                                                .min_w(px(14.))
                                                .h(px(14.))
                                                .px(px(3.))
                                                .rounded_full()
                                                .bg(rgb(c.link))
                                                .h_flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(9.5))
                                                .font_semibold()
                                                .text_color(rgb(0xffffff))
                                                .child(if activity_badge > 99 {
                                                    "99+".to_string()
                                                } else {
                                                    activity_badge.to_string()
                                                }),
                                        )
                                    })
                            })
                            .child(self.sidebar_filter_sort_button(archived_count, cx)),
                    ),
            )
            // Primary navigation: reference px-2, 4px rhythm, 32px rows.
            .child(
                div()
                    .v_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .px_2()
                    .pt_1()
                    .pb_1()
                    .child(
                        Button::new("new-task")
                            .ghost()
                            .small()
                            .h(SIDEBAR_NAV_ROW_HEIGHT)
                            .rounded(SIDEBAR_NAV_RADIUS)
                            .justify_start()
                            .w_full()
                            .child(
                                div()
                                    .w_full()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Icon::new(Glyph::CirclePlus).size(px(16.)).flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .child(self.tr("新线程", "New thread")),
                                    )
                                    .child(
                                        div()
                                            .ml_auto()
                                            .flex_shrink_0()
                                            .text_size(px(11.))
                                            .font_normal()
                                            .text_color(rgba(c.foreground_subtlest))
                                            .child(if cfg!(target_os = "macos") {
                                                "⌘ N"
                                            } else {
                                                "Ctrl+N"
                                            }),
                                    ),
                            )
                            .accessibility_label(self.tr("新线程", "New thread"))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.new_conversation(window, cx)
                                }),
                            ),
                    )
                    .child(
                        sidebar_action(
                            "automation-nav",
                            self.tr("自动化", "Automations"),
                            Glyph::CalendarClock,
                        )
                        .w_full()
                        .selected(automations_active)
                        .toggled(automations_active)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar.selected_nav = "automations";
                            this.settings_ui.show_settings = false;
                            cx.notify();
                        })),
                    )
                    .child(
                        sidebar_action("skills-nav", self.t().skills_tools, Glyph::Blocks)
                            .w_full()
                            .selected(skills_active)
                            .toggled(skills_active)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar.selected_nav = "skills";
                                this.settings_ui.show_settings = false;
                                cx.notify();
                            })),
                    )
                    .when(
                        self.is_code_review_nav_pinned()
                            || self.sidebar.selected_nav == "code_review",
                        |nav| {
                            let active = self.sidebar.selected_nav == "code_review"
                                && !self.settings_ui.show_settings;
                            nav.child(
                                sidebar_action(
                                    "code-review-nav",
                                    self.tr("代码评审", "Code Review"),
                                    Glyph::GitPullRequest,
                                )
                                .w_full()
                                .selected(active)
                                .toggled(active)
                                .on_click(cx.listener(
                                    |this, _, w, cx| this.open_code_review_workbench_action(w, cx),
                                )),
                            )
                        },
                    ),
            )
            // Spacing to divider: 21pt (42 Retina px), landing divider at Retina y=352
            .child(div().h(SIDEBAR_NAV_TO_TASKS_GAP))
            // 1px horizontal divider matching Pi Desktop 3.16.2 reference at Retina y=352
            .child(div().w_full().px_3().child(div().w_full().h(px(1.)).bg(
                if Theme::global(cx).is_dark() {
                    rgb(0x3d3d3d)
                } else {
                    rgba(c.card_border)
                },
            )))
            // Projects and tasks list
            .child(self.sidebar_projects_and_tasks_list(
                &visible_conversations,
                archived_count,
                &query,
                c,
                cx,
            ))
            // Footer: Left User profile "连接使用", Right Smartphone + Settings gear
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .pt_2()
                    .pb_4()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("sidebar-profile")
                            .ghost()
                            .small()
                            .h(px(32.))
                            .rounded(px(8.))
                            .px_2()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_ui.show_settings = true;
                                this.settings_ui.settings_section = SettingsSection::Providers;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(22.))
                                            .h(px(22.))
                                            .rounded_full()
                                            .bg(rgba(c.card_border))
                                            .h_flex()
                                            .items_center()
                                            .justify_center()
                                            .child(div().w(px(10.)).h(px(10.)).rounded_full().bg(
                                                if self.has_active_model_credential() {
                                                    rgb(c.accent_green)
                                                } else {
                                                    rgba(c.foreground_subtle)
                                                },
                                            )),
                                    )
                                    .child({
                                        let (en_acct, _, en_ch, _, _, _) =
                                            self.provider_ui.provider_registry.enabled_counts();
                                        let connected = self.has_active_model_credential();
                                        let label: SharedString = if connected
                                            && (en_acct > 0 || en_ch > 0)
                                        {
                                            match self.language {
                                                Language::Chinese => {
                                                    format!("{en_acct} 账户 · {en_ch} 渠道").into()
                                                }
                                                Language::English => {
                                                    format!("{en_acct} acct · {en_ch} ch").into()
                                                }
                                            }
                                        } else {
                                            self.tr("连接使用", "Connect").into()
                                        };
                                        div()
                                            .text_size(px(13.))
                                            .font_normal()
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(label)
                                    }),
                            )
                            .tooltip(self.tr("模型服务与登录设置", "Provider & Login Settings")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                Button::new("sidebar-mobile")
                                    .ghost()
                                    .small()
                                    .h(px(28.))
                                    .w(px(28.))
                                    .p_0()
                                    .icon(Glyph::FileKey)
                                    .tooltip(self.tr("配置同步与分享", "Config Sync & Share"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_ui.show_settings = true;
                                        this.settings_ui.settings_section =
                                            SettingsSection::AgentConfig;
                                        this.settings_ui
                                            .settings_expanded_cards
                                            .insert("advanced-sync");
                                        cx.notify();
                                    })),
                            )
                            .child(
                                sidebar_action("settings-nav", self.t().settings, Glyph::Settings)
                                    .selected(self.settings_ui.show_settings)
                                    .toggled(self.settings_ui.show_settings)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_ui.show_settings =
                                            !this.settings_ui.show_settings;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}
