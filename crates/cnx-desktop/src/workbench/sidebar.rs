use super::*;

impl PiDesktopApp {
    pub(crate) fn sidebar(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self.sidebar.search_input.read(cx).value().to_lowercase();
        let (archived_count, visible_indices) = self.compute_sidebar_visible_indices(&query);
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
            .child(
                div()
                    .pt(px(10.))
                    .h(px(56.))
                    .pl(px(if cfg!(target_os = "macos") { 96. } else { 16. }))
                    .pr_2()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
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
                    .child(crate::ui_primitives::window_drag_spacer())
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                icon_button(
                                    "toggle-search",
                                    format!(
                                        "{} ({})",
                                        self.tr("搜索", "Search"),
                                        crate::ui_primitives::shortcut_label("⌘K", "Ctrl+K")
                                    ),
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
                                                this.overlay_ui.side_pane_full_view = false;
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
                                            .child(self.tr("新对话", "New thread")),
                                    )
                                    .child(
                                        div()
                                            .ml_auto()
                                            .flex_shrink_0()
                                            .text_size(px(11.))
                                            .font_normal()
                                            .text_color(rgba(c.foreground_subtlest))
                                            .child(crate::ui_primitives::shortcut_label(
                                                "⌘ N", "Ctrl+N",
                                            )),
                                    ),
                            )
                            .accessibility_label(self.tr("新对话", "New thread"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.overlay_ui.side_pane_full_view = false;
                                this.new_conversation(window, cx)
                            })),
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
                            this.overlay_ui.side_pane_full_view = false;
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
                                this.overlay_ui.side_pane_full_view = false;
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
                                    self.tr("PR / MR 评审", "PR / MR"),
                                    Glyph::GitPullRequest,
                                )
                                .w_full()
                                .selected(active)
                                .toggled(active)
                                .on_click(cx.listener(
                                    |this, _, w, cx| {
                                        this.overlay_ui.side_pane_full_view = false;
                                        this.open_code_review_workbench_action(w, cx)
                                    },
                                )),
                            )
                        },
                    ),
            )
            .child(div().h(SIDEBAR_NAV_TO_TASKS_GAP))
            .child(
                div()
                    .w_full()
                    .px_3()
                    .child(div().w_full().h(px(1.)).bg(rgba(c.card_border))),
            )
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
                                this.overlay_ui.side_pane_full_view = false;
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
                                        this.overlay_ui.side_pane_full_view = false;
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
                                        this.overlay_ui.side_pane_full_view = false;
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
