use super::*;
use crate::toast_stack::ToastKind;

#[derive(Clone, Debug)]
pub(crate) struct PendingHookAdmissionRow {
    pub trust_key: String,
    pub hook_name: String,
    pub event_label: String,
    pub command_preview: String,
    pub current_hash: String,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingWorkspaceAdmissionBundle {
    pub hooks: Vec<PendingHookAdmissionRow>,
    pub mcp_declarations: Vec<file_browser::WorkspaceMcpDeclaration>,
    pub scoped_digest_key: String,
}

impl PendingWorkspaceAdmissionBundle {
    pub fn total_count(&self) -> usize {
        self.hooks.len() + self.mcp_declarations.len()
    }
}

pub(crate) fn compute_scoped_admission_key(
    workspace_key: &str,
    session_id: &str,
    hook_digests: &[(String, String)],
    mcp_digests: &[(String, String)],
) -> String {
    let mut payload = String::new();
    for (k, h) in hook_digests {
        payload.push_str("hook:");
        payload.push_str(k);
        payload.push('=');
        payload.push_str(h);
        payload.push('\n');
    }
    for (k, h) in mcp_digests {
        payload.push_str("mcp:");
        payload.push_str(k);
        payload.push('=');
        payload.push_str(h);
        payload.push('\n');
    }
    let digest = file_browser::sha256_hex(payload.as_bytes());
    format!("{workspace_key}::{session_id}::{digest}")
}

impl PiDesktopApp {
    pub(crate) fn pending_workspace_admission(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<PendingWorkspaceAdmissionBundle> {
        if self.is_standalone_active_workspace() {
            return None;
        }
        let ws = self.active_workspace_dir();
        let ws_key = workspace_trust::canonical_workspace_key(&ws);

        let mut hooks = Vec::new();
        let mut hook_digests = Vec::new();
        if self.preferences.enforce_hook_hash_trust {
            let entries = self.cached_hook_trust_entries(cx);
            for entry in entries.iter() {
                if !entry.hook.enabled {
                    continue;
                }
                if let cnx_runtime::HookTrustStatus::NeedsReview { current_hash, .. } =
                    &entry.status
                {
                    let cmd_line = entry
                        .hook
                        .command
                        .lines()
                        .next()
                        .unwrap_or("")
                        .trim()
                        .chars()
                        .take(56)
                        .collect::<String>();
                    let name = if entry.hook.name.trim().is_empty() {
                        entry.hook.id.clone()
                    } else {
                        entry.hook.name.clone()
                    };
                    hook_digests.push((entry.trust_key.clone(), current_hash.clone()));
                    hooks.push(PendingHookAdmissionRow {
                        trust_key: entry.trust_key.clone(),
                        hook_name: name,
                        event_label: format!("{:?}", entry.hook.event),
                        command_preview: cmd_line,
                        current_hash: current_hash.clone(),
                    });
                }
            }
        }

        let mcp_report = self.cached_workspace_mcp_scan(cx);
        let mut mcp_declarations = Vec::new();
        let mut mcp_digests = Vec::new();
        for decl in &mcp_report.declarations {
            let trust_key = Self::workspace_mcp_trust_key(&ws, decl);
            let is_trusted = self
                .preferences
                .trusted_workspace_mcp_hashes
                .get(&trust_key)
                .is_some_and(|saved| saved == &decl.sha256_digest);
            if !is_trusted {
                mcp_digests.push((trust_key, decl.sha256_digest.clone()));
                mcp_declarations.push(decl.clone());
            }
        }

        if hooks.is_empty() && mcp_declarations.is_empty() {
            return None;
        }

        hook_digests.sort();
        mcp_digests.sort();
        let scoped_digest_key =
            compute_scoped_admission_key(&ws_key, &self.session.id, &hook_digests, &mcp_digests);

        if self
            .overlay_ui
            .ignored_admission_digests
            .contains(&scoped_digest_key)
        {
            return None;
        }

        Some(PendingWorkspaceAdmissionBundle {
            hooks,
            mcp_declarations,
            scoped_digest_key,
        })
    }

    pub(crate) fn trust_pending_workspace_admissions_action(&mut self, cx: &mut Context<Self>) {
        let Some(bundle) = self.pending_workspace_admission(cx) else {
            self.overlay_ui.admission_popover_open = false;
            cx.notify();
            return;
        };
        let ws = self.active_workspace_dir();
        let hook_count = bundle.hooks.len();
        let mcp_count = bundle.mcp_declarations.len();

        for h in bundle.hooks {
            self.preferences
                .trusted_hook_hashes
                .insert(h.trust_key, h.current_hash);
        }
        for decl in &bundle.mcp_declarations {
            let key = Self::workspace_mcp_trust_key(&ws, decl);
            self.preferences
                .trusted_workspace_mcp_hashes
                .insert(key, decl.sha256_digest.clone());
        }

        self.overlay_ui.admission_popover_open = false;
        self.overlay_ui
            .read_admission_digests
            .insert(bundle.scoped_digest_key);
        self.invalidate_hook_trust_cache();
        self.invalidate_workspace_mcp_scan();
        self.schedule_save(cx);
        let summary = if self.language == Language::Chinese {
            format!("已信任 {hook_count} 项 Hook 与 {mcp_count} 项工作区 MCP 声明")
        } else {
            format!("Trusted {hook_count} hook(s) and {mcp_count} workspace MCP declaration(s)")
        };
        self.push_toast(ToastKind::Success, summary, None, cx);
        this_notify_composer_and_root(self, cx);
    }

    pub(crate) fn render_composer_admission_trigger(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bundle = self.pending_workspace_admission(cx)?;
        let total = bundle.total_count();
        let scoped_key = bundle.scoped_digest_key.clone();
        let is_unread = !self
            .overlay_ui
            .read_admission_digests
            .contains(&scoped_key);
        let popover_open = self.overlay_ui.admission_popover_open;
        let is_dark = Theme::global(cx).is_dark();
        let sky_unread = c.workspace_admission_unread;

        let tip = if self.language == Language::Chinese {
            format!("待审核工作区声明 ({total})：点击查看未信任的 Hook / .mcp.json")
        } else {
            format!("Pending workspace declarations ({total}): review untrusted Hooks / .mcp.json")
        };

        let key_for_toggle = scoped_key.clone();
        let trigger_btn = composer_toolbar::button("composer-workspace-admission")
            .ghost()
            .h(composer_toolbar::ACTION_SIZE)
            .px(px(7.))
            .flex_shrink_0()
            .when(popover_open, |b| {
                b.bg(rgba(c.selected))
                    .border_color(rgba(c.dock_border_active))
            })
            .tooltip(tip)
            .accessibility_label(self.tr("待审核工作区声明", "Pending workspace declarations"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.overlay_ui.admission_popover_open = !this.overlay_ui.admission_popover_open;
                if this.overlay_ui.admission_popover_open {
                    this.overlay_ui
                        .read_admission_digests
                        .insert(key_for_toggle.clone());
                }
                this_notify_composer_and_root(this, cx);
            }))
            .child(
                div()
                    .relative()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Icon::new(Glyph::ShieldAlert)
                            .size(px(14.))
                            .text_color(if is_unread {
                                gpui::Hsla::from(rgb(sky_unread))
                            } else {
                                gpui::Hsla::from(rgb(c.workflow_active))
                            }),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(11.5))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .font_features(crate::theme::tabular_nums())
                            .font_medium()
                            .text_color(if is_unread {
                                gpui::Hsla::from(rgb(sky_unread))
                            } else {
                                gpui::Hsla::from(rgba(c.foreground_subtle))
                            })
                            .child(total.to_string()),
                    )
                    .when(is_unread, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-2.))
                                .right(px(-4.))
                                .w(px(6.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(rgb(sky_unread)),
                        )
                    }),
            );

        let mut wrapper = div()
            .relative()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .child(trigger_btn);

        if popover_open {
            let has_mcp = !bundle.mcp_declarations.is_empty();
            let key_for_ignore = scoped_key;
            let popover_card = div()
                .id("composer-admission-popover-card")
                .w(px(364.))
                .rounded(px(12.))
                .bg(rgb(c.card_bg))
                .border_1()
                .border_color(rgba(c.dock_border_active))
                .shadow(crate::theme::toast_shadows(is_dark))
                .p(px(12.))
                .v_flex()
                .gap(px(10.))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .w(px(7.))
                                        .h(px(7.))
                                        .rounded_full()
                                        .bg(rgb(sky_unread)),
                                )
                                .child(
                                    div()
                                        .text_size(self.ui_text(13.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .child(self.tr(
                                            "待准入的工作区 Hook 与 MCP 声明",
                                            "Pending Workspace Hook & MCP Admission",
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id("composer-admission-close")
                                .w(px(22.))
                                .h(px(22.))
                                .rounded(px(6.))
                                .h_flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_color(rgba(c.foreground_subtlest))
                                .hover(|s| {
                                    s.bg(rgba(c.hover)).text_color(rgb(c.text_primary))
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overlay_ui.admission_popover_open = false;
                                    this_notify_composer_and_root(this, cx);
                                }))
                                .child(Icon::new(Glyph::X).size(px(13.))),
                        ),
                )
                .child(
                    div()
                        .text_size(self.ui_text(11.5))
                        .line_height(px(16.))
                        .text_color(rgba(c.muted_foreground))
                        .child(self.tr(
                            "检测到工作区包含尚未授权 SHA-256 指纹的本地声明，审核通过前不会自动放行潜在高风险执行。",
                            "Untrusted workspace declarations detected. Execution stays gated until their SHA-256 digest is reviewed.",
                        )),
                )
                .child(
                    div()
                        .id("composer-admission-items-scroll")
                        .max_h(px(196.))
                        .overflow_y_scroll()
                        .v_flex()
                        .gap(px(6.))
                        .children(bundle.hooks.into_iter().enumerate().map(|(idx, hk)| {
                            div()
                                .id(SharedString::from(format!("admission-hook-{idx}")))
                                .rounded(px(8.))
                                .bg(rgba(c.card_user_bg))
                                .px(px(10.))
                                .py(px(7.))
                                .v_flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(self.ui_text(12.))
                                                .font_medium()
                                                .text_color(rgb(c.text_primary))
                                                .truncate()
                                                .child(format!("Hook · {}", hk.hook_name)),
                                        )
                                        .child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.selected))
                                                .text_size(px(10.5))
                                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                                .text_color(rgb(c.workflow_active))
                                                .child(hk.event_label),
                                        ),
                                )
                                .when(!hk.command_preview.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .text_size(px(11.))
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(hk.command_preview),
                                    )
                                })
                        }))
                        .children(bundle.mcp_declarations.into_iter().enumerate().map(
                            |(idx, decl)| {
                                let env_hint = if decl.env_keys.is_empty() {
                                    String::new()
                                } else {
                                    format!("env: {}", decl.env_keys.join(", "))
                                };
                                div()
                                    .id(SharedString::from(format!("admission-mcp-{idx}")))
                                    .rounded(px(8.))
                                    .bg(rgba(c.card_user_bg))
                                    .px(px(10.))
                                    .py(px(7.))
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .truncate()
                                                    .child(format!("MCP · {}", decl.server_id)),
                                            )
                                            .child(
                                                div()
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgba(c.selected))
                                                    .text_size(px(10.5))
                                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                                    .text_color(rgb(sky_unread))
                                                    .child(decl.source_rel_path),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(decl.transport_summary),
                                    )
                                    .when(!env_hint.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                                .text_color(rgba(c.foreground_subtlest))
                                                .truncate()
                                                .child(env_hint),
                                        )
                                    })
                            },
                        )),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .pt(px(2.))
                        .child(
                            Button::new("composer-admission-ignore")
                                .ghost()
                                .small()
                                .h(px(28.))
                                .rounded(px(6.))
                                .child(self.tr("本会话忽略", "Ignore"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.overlay_ui
                                        .ignored_admission_digests
                                        .insert(key_for_ignore.clone());
                                    this.overlay_ui.admission_popover_open = false;
                                    this_notify_composer_and_root(this, cx);
                                })),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    Button::new("composer-admission-review")
                                        .outline()
                                        .small()
                                        .h(px(28.))
                                        .rounded(px(6.))
                                        .child(self.tr("去设置审核", "Review"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.overlay_ui.admission_popover_open = false;
                                            this.settings_ui.show_settings = true;
                                            this.settings_ui.settings_section =
                                                SettingsSection::AgentCapabilities;
                                            this.settings_ui.extensions_tab =
                                                if has_mcp { 0 } else { 1 };
                                            this.settings_ui
                                                .settings_expanded_cards
                                                .insert("hooks-card");
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("composer-admission-trust-all")
                                        .primary()
                                        .small()
                                        .h(px(28.))
                                        .rounded(px(6.))
                                        .child(self.tr("信任当前声明", "Trust"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trust_pending_workspace_admissions_action(cx);
                                        })),
                                ),
                        ),
                );

            wrapper = wrapper.child(
                gpui::deferred(
                    gpui::anchored()
                        .anchor(Anchor::BottomLeft)
                        .snap_to_window_with_margin(px(12.))
                        .offset(point(px(0.), px(-8.)))
                        .child(popover_card),
                )
                .with_priority(3),
            );
        }

        Some(wrapper.into_any_element())
    }
}

fn this_notify_composer_and_root(this: &mut PiDesktopApp, cx: &mut Context<PiDesktopApp>) {
    this.notify_composer(cx);
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::compute_scoped_admission_key;

    #[std::prelude::v1::test]
    fn admission_key_rotates_on_workspace_session_or_digest_change() {
        let hooks = vec![("ws::pre".to_string(), "abc123".to_string())];
        let mcps = vec![("ws::.mcp.json::pg".to_string(), "def456".to_string())];
        let k1 = compute_scoped_admission_key("/repo/a", "sess-1", &hooks, &mcps);
        let k_same = compute_scoped_admission_key("/repo/a", "sess-1", &hooks, &mcps);
        let k_new_sess = compute_scoped_admission_key("/repo/a", "sess-2", &hooks, &mcps);
        let k_mutated = compute_scoped_admission_key(
            "/repo/a",
            "sess-1",
            &hooks,
            &[("ws::.mcp.json::pg".to_string(), "tampered999".to_string())],
        );
        assert_eq!(k1, k_same);
        assert_ne!(k1, k_new_sess);
        assert_ne!(k1, k_mutated);
    }
}
