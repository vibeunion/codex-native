use super::*;

impl PiDesktopApp {
    #[allow(
        clippy::too_many_arguments,
        reason = "GPUI layout composition keeps independent stage, timing, theme, and context inputs explicit"
    )]
    pub(super) fn workflow_stage(
        &self,
        scope: WorkflowScope<'_>,
        stage: &Stage,
        has_next: bool,
        show_nodes: bool,
        show_heading: bool,
        first_ordinal: usize,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let geometry = workflow_stage_geometry();
        div()
            .relative()
            .w(px(168.))
            .flex_shrink_0()
            .v_flex()
            // The reference leaves 8px between the 24px station row and pills.
            .gap(px(geometry.stage_to_pill_gap))
            .child(
                div()
                    .h(px(geometry.heading_height))
                    .w(px(if has_next { 192. } else { 168. }))
                    .h_flex()
                    .gap_0()
                    .items_center()
                    // Only the lamp, name and progress fold. The rail is a
                    // sibling so a station hidden under a ledge never cuts the
                    // track between its open neighbours.
                    .child(
                        div()
                            .h_flex()
                            .min_w_0()
                            .flex_shrink_1()
                            .items_center()
                            .when(!show_heading, |header| header.opacity(0.))
                            .child(
                                // Lamp centre sits at 17px; the reference's
                                // 12px margins around the 10px lamp put the
                                // name at 34px.
                                div()
                                    .w(px(34.))
                                    .pl(px(9.))
                                    .flex_shrink_0()
                                    .h_flex()
                                    .justify_start()
                                    .child(stage_marker(
                                        stage.status,
                                        c,
                                        self.preferences.reduced_motion,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_shrink_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_medium()
                                    .text_color(if stage.status == Status::Waiting {
                                        rgba(c.foreground_subtle)
                                    } else {
                                        rgb(c.text_primary)
                                    })
                                    .child(stage.label.clone()),
                            )
                            .when_some(stage.visible_progress(), |header, progress| {
                                header.child(
                                    div()
                                        .ml(px(8.))
                                        .flex_shrink_0()
                                        .text_size(px(12.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(format!(
                                            "{}/{}",
                                            progress.settled, progress.observed
                                        )),
                                )
                            }),
                    )
                    .when(has_next, |header| {
                        header.child(
                            div()
                                .flex_1()
                                .min_w(px(12.))
                                .ml(px(10.))
                                .mr(px(-6.))
                                .h(px(1.))
                                .bg(rgb(c.workflow_connector)),
                        )
                    }),
            )
            .when(show_nodes, |column| {
                // Header-to-pills is 8px; pills themselves stay on the
                // reference's tighter 6px rhythm.
                let roster = stage_roster(&stage.nodes);
                let indexes: Vec<_> = match roster.as_ref() {
                    Some(roster) => roster.visible_indexes(false),
                    None => (0..stage.nodes.len()).collect(),
                };
                let mut rows = div().w_full().v_flex().gap(px(6.)).children(
                    indexes.into_iter().enumerate().map(|(position, index)| {
                        let node = &stage.nodes[index];
                        WorkflowEntrance::arrive(
                            scope.key(&["node-enter", &stage.id, &node.id]),
                            self.workflow_node(scope, stage, node, NodeSurface::Timeline, c, cx),
                            pill_delay(first_ordinal.saturating_add(position)),
                            self.preferences.reduced_motion,
                        )
                    }),
                );
                if let Some(roster) = roster {
                    rows = rows.child(self.workflow_more_row(
                        scope,
                        stage,
                        &roster,
                        None,
                        pill_delay(first_ordinal.saturating_add(roster.pinned.len())),
                        c,
                        cx,
                    ));
                }
                column.child(rows)
            })
            .into_any_element()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "GPUI layout composition keeps independent roster, timing, theme, and context inputs explicit"
    )]
    pub(crate) fn workflow_more_row(
        &self,
        scope: WorkflowScope<'_>,
        stage: &Stage,
        roster: &StageRoster,
        door: Option<bool>,
        enter_delay: std::time::Duration,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = if self.language == Language::Chinese {
            format!("还有 {} 个", roster.rest.len())
        } else {
            format!("{} more", roster.rest.len())
        };
        let action = match door {
            None => self.tr("查看阶段名册", "View stage roster"),
            Some(true) => self.tr("收起其余参与者", "Collapse remaining participants"),
            Some(false) => self.tr("展开其余参与者", "Expand remaining participants"),
        };
        let title = format!("{} · {} · {}", stage.label, label, action);
        let session_id = scope.session.to_owned();
        let workflow_id = scope.workflow.to_owned();
        let stage_id = stage.id.clone();
        let ring = cx.theme().ring;
        let key = scope.key(&[
            if door.is_some() {
                "pane-roster"
            } else {
                "roster"
            },
            &stage.id,
        ]);
        let button = gpui_kit::base::Button::new(key.clone())
            .active(|style| style.bg(rgba(c.workflow_node_hover)))
            .cursor_pointer()
            .w_full()
            .h(px(32.))
            .pl(px(8.))
            .pr(px(10.))
            .rounded(px(16.))
            .focus_visible(move |style| style.shadow(digest_focus_ring(ring)))
            .when_some(door, |button, expanded| button.aria_expanded(expanded))
            .accessibility_label(title.clone())
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                if door.is_some() {
                    if let Some(pane) = this.workflow_pane.as_mut().filter(|pane| {
                        pane.session_id == session_id && pane.workflow_id == workflow_id
                    }) {
                        pane.phases.toggle_listed(&stage_id);
                    }
                } else {
                    this.open_workflow_pane(&session_id, &workflow_id, Some(&stage_id), window, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let faces = roster
            .deck
            .iter()
            .map(|&node| {
                div()
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .shadow(vec![BoxShadow::new(px(0.), px(0.), rgb(c.root_bg).into())
                        .spread_radius(px(1.5))])
                    .child(role_badge(
                        &stage.nodes[node],
                        c,
                        self.preferences.reduced_motion,
                    ))
                    .into_any_element()
            })
            .collect();
        let row = div()
            .min_w_0()
            .h_flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .child(label),
            )
            .when(door == Some(false), |row| {
                row.child(
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(roster_tally(stage, &roster.rest, c, self.language)),
                )
            })
            .when(door.is_none() && roster.failed > 0, |row| {
                row.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(3.))
                        .text_size(px(10.))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_color(rgb(c.workflow_error))
                        .child(Icon::new(Glyph::CircleX).size(px(10.)))
                        .child(roster.failed.to_string()),
                )
            });
        roster_more::RosterMore {
            id: key.into(),
            button,
            faces,
            row,
            colors: *c,
            door,
            enter_delay,
            reduced_motion: self.preferences.reduced_motion,
        }
        .into_any_element()
    }

    pub(crate) fn workflow_node(
        &self,
        scope: WorkflowScope<'_>,
        stage: &Stage,
        node: &Node,
        surface: NodeSurface,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let chinese = self.language == Language::Chinese;
        let compact = surface == NodeSurface::Roll;
        let geometry = workflow_stage_geometry();
        let key = scope.key(&[
            if surface == NodeSurface::Timeline {
                "node"
            } else {
                "pane-node"
            },
            &stage.id,
            &node.id,
        ]);
        let openable = node_has_detail(node);
        let expanded = openable && self.transcript_ui.expanded_tools.contains(&key);
        let detail_key = key.clone();
        let label = format!("{} · {}", node.label, status_label(node.status, chinese));
        let content = div()
            .h_flex()
            .items_center()
            .gap(px(if compact { 6. } else { 8. }))
            .w_full()
            .min_w_0()
            .child(role_badge(node, c, self.preferences.reduced_motion))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(if node.status == Status::Waiting {
                        rgba(c.foreground_subtle)
                    } else {
                        rgb(c.text_primary)
                    })
                    .child(node.label.clone()),
            )
            .when_some(node.model_id.clone(), |row, m| {
                row.child(
                    div()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(rgba(c.card_user_bg))
                        .text_size(px(9.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(m),
                )
            })
            .when(node.status != Status::Waiting, |row| {
                row.child(node_status_mark(
                    node.status,
                    self.preferences.reduced_motion,
                    c,
                ))
            });
        let pill = if openable {
            let ring = cx.theme().ring;
            gpui_kit::base::Button::new(key.clone())
                .when(!compact, |button| button.bg(rgba(c.workflow_node_bg)))
                .hover(|style| style.bg(rgba(c.workflow_node_hover)))
                .active(|style| style.bg(rgba(c.workflow_node_hover)))
                .cursor_pointer()
                .w_full()
                .h(px(if compact {
                    24.
                } else {
                    geometry.agent_pill_height
                }))
                .pl(px(if compact {
                    4.
                } else {
                    geometry.agent_pill_padding_left
                }))
                .pr(px(if compact {
                    6.
                } else {
                    geometry.agent_pill_padding_right
                }))
                .rounded(px(16.))
                .focus_visible(move |style| {
                    style
                        .bg(rgba(c.workflow_node_hover))
                        .shadow(digest_focus_ring(ring))
                })
                .aria_expanded(expanded)
                .justify_start()
                .accessibility_label(format!(
                    "{} · {}",
                    label,
                    self.tr("查看详情", "View details")
                ))
                .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                .child(content)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_tool_expansion(&key);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .into_any_element()
        } else {
            // Like the reference span, a static pill has no tab stop or hover
            // action. Pointer clicks may still bubble to the digest collapse.
            div()
                .id(key)
                .w_full()
                .h(px(if compact {
                    24.
                } else {
                    geometry.agent_pill_height
                }))
                .pl(px(if compact {
                    4.
                } else {
                    geometry.agent_pill_padding_left
                }))
                .pr(px(if compact {
                    6.
                } else {
                    geometry.agent_pill_padding_right
                }))
                .rounded(px(16.))
                .when(!compact, |row| row.bg(rgba(c.workflow_node_bg)))
                .h_flex()
                .items_center()
                .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                .child(content)
                .into_any_element()
        };
        let is_running_agent = node.status == Status::Running && node.kind == NodeKind::Agent;
        let wf_id_for_ctrl = scope.workflow.to_string();
        let node_id_for_ctrl = node.id.clone();
        let steer_targeted = self.aux_ui.subagent_steer_target.as_ref()
            == Some(&(wf_id_for_ctrl.clone(), node_id_for_ctrl.clone()));
        div()
            .w_full()
            .min_w_0()
            .v_flex()
            .gap_1()
            .child(pill)
            .when(is_running_agent, |row| {
                let wf_s = wf_id_for_ctrl.clone();
                let nd_s = node_id_for_ctrl.clone();
                let wf_stop = wf_id_for_ctrl.clone();
                let nd_stop = node_id_for_ctrl.clone();
                let steer_lbl = self.tr("纠偏", "Steer");
                let stop_lbl = self.tr("中止", "Stop");
                row.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .pl(px(6.))
                        .child(
                            Button::new(format!("{detail_key}-steer-btn"))
                                .ghost()
                                .xsmall()
                                .selected(steer_targeted)
                                .child(steer_lbl)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let target = (wf_s.clone(), nd_s.clone());
                                    if this.aux_ui.subagent_steer_target.as_ref() == Some(&target) {
                                        this.aux_ui.subagent_steer_target = None;
                                    } else {
                                        this.aux_ui.subagent_steer_target = Some(target);
                                        let focus =
                                            this.aux_ui.subagent_steer_input.focus_handle(cx);
                                        window.focus(&focus, cx);
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(format!("{detail_key}-stop-btn"))
                                .ghost()
                                .xsmall()
                                .child(stop_lbl)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.stop_subagent_node(wf_stop.clone(), nd_stop.clone(), cx);
                                    cx.stop_propagation();
                                })),
                        ),
                )
            })
            .when(steer_targeted && is_running_agent, |row| {
                let wf_send = wf_id_for_ctrl.clone();
                let nd_send = node_id_for_ctrl.clone();
                row.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .pl(px(6.))
                        .child(
                            div().flex_1().child(
                                gpui_kit::component::input::Input::new(
                                    &self.aux_ui.subagent_steer_input,
                                )
                                .h(px(26.)),
                            ),
                        )
                        .child(
                            Button::new(format!("{detail_key}-steer-send"))
                                .primary()
                                .xsmall()
                                .child(self.tr("发送", "Send"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.steer_subagent_node(
                                        wf_send.clone(),
                                        nd_send.clone(),
                                        window,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                })),
                        ),
                )
            })
            .when_some(node.worktree_path.clone(), |row, wt_path| {
                let branch_txt = node
                    .branch_name
                    .clone()
                    .unwrap_or_else(|| "worktree".into());
                let diff_txt = node.diff_stat.clone();
                let test_txt = node.test_summary.clone();
                let wt_apply = wt_path.clone();
                let wt_clean = wt_path;
                let branch_clean = node.branch_name.clone();
                let finished = node.status != Status::Running;
                row.child(
                    div()
                        .v_flex()
                        .gap(px(4.))
                        .pl(px(8.))
                        .pr(px(4.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(rgba(c.card_user_bg))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_medium()
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(format!("Branch: {branch_txt}")),
                                )
                                .when(finished, |actions| {
                                    actions
                                        .child(
                                            Button::new(format!("{detail_key}-wt-apply"))
                                                .primary()
                                                .xsmall()
                                                .child(self.tr("应用到主工作区", "Apply to Main"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.apply_swarm_node_worktree_action(
                                                        wt_apply.clone(),
                                                        cx,
                                                    );
                                                    cx.stop_propagation();
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("{detail_key}-wt-clean"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("清理", "Clean Worktree"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.remove_swarm_node_worktree_action(
                                                        wt_clean.clone(),
                                                        branch_clean.clone(),
                                                        cx,
                                                    );
                                                    cx.stop_propagation();
                                                })),
                                        )
                                }),
                        )
                        .when_some(diff_txt, |col, stat| {
                            col.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgba(c.foreground_subtlest))
                                    .child(stat),
                            )
                        })
                        .when_some(test_txt, |col, summary| {
                            let is_fail = summary.starts_with("FAIL");
                            col.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(if is_fail {
                                        rgb(c.workflow_error)
                                    } else {
                                        rgba(c.foreground_subtle)
                                    })
                                    .child(summary),
                            )
                        }),
                )
            })
            .when(expanded, |row| {
                row.child(
                    div()
                        .id(format!("{detail_key}-detail-scroll"))
                        .w_full()
                        .p_2()
                        .min_w_0()
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .text_size(px(12.))
                        .child(gpui_kit::base::SelectableText::new(
                            format!("{detail_key}-detail"),
                            node.detail.clone(),
                        )),
                )
            })
    }

    pub(super) fn workflow_configure_bar(
        &self,
        scope: WorkflowScope<'_>,
        workflow: &WorkflowSnapshot,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let live_amendment = if scope.session == self.session.id {
            self.workflow_controls.amendment(&workflow.id)
        } else {
            None
        };
        let current_concurrency = live_amendment
            .as_ref()
            .map(|a| a.max_concurrency)
            .or_else(|| workflow.meta.as_ref().and_then(|m| m.max_concurrency))
            .unwrap_or(5)
            .clamp(1, 5);
        let current_tier = live_amendment
            .as_ref()
            .and_then(|a| a.model_tier_override.clone())
            .or_else(|| {
                workflow
                    .meta
                    .as_ref()
                    .and_then(|m| m.model_tier_override.clone())
            });
        let session_id = scope.session.to_string();
        let wf_id = workflow.id.clone();

        let concurrency_row = [1usize, 2, 3, 5].into_iter().fold(
            div().h_flex().items_center().gap_1(),
            |row, cap| {
                let sid = session_id.clone();
                let wid = wf_id.clone();
                let tier = current_tier.clone();
                row.child(
                    Button::new(format!("wf-cfg-cap-{}-{cap}", workflow.id))
                        .small()
                        .ghost()
                        .selected(current_concurrency == cap)
                        .child(format!("{cap}x"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_workflow_amendment_action(&sid, &wid, cap, tier.clone(), cx);
                        })),
                )
            },
        );

        let tier_specs: [(&str, Option<&str>, (&str, &str)); 3] = [
            ("inherit", None, ("继承", "Inherit")),
            ("fast", Some("fast"), ("轻量", "Fast")),
            ("strong", Some("strong"), ("高阶", "Strong")),
        ];
        let tier_row = tier_specs.into_iter().fold(
            div().h_flex().items_center().gap_1(),
            |row, (slug, val, (zh, en))| {
                let sid = session_id.clone();
                let wid = wf_id.clone();
                let active = current_tier.as_deref() == val;
                let next_tier = val.map(str::to_string);
                row.child(
                    Button::new(format!("wf-cfg-tier-{}-{slug}", workflow.id))
                        .small()
                        .ghost()
                        .selected(active)
                        .child(self.tr(zh, en))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_workflow_amendment_action(
                                &sid,
                                &wid,
                                current_concurrency,
                                next_tier.clone(),
                                cx,
                            );
                        })),
                )
            },
        );

        let sid_resume = session_id.clone();
        let wid_resume = wf_id.clone();
        div()
            .w_full()
            .min_w_0()
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgba(c.workflow_node_bg))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("并发上限", "Concurrency")),
                    )
                    .child(concurrency_row),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("模型层级", "Model tier")),
                    )
                    .child(tier_row),
            )
            .child(div().flex_1())
            .when(
                workflow.status != Status::Running && session_id == self.session.id,
                |bar| {
                    bar.child(
                        Button::new(format!("wf-cfg-amend-resume-{}", workflow.id))
                            .small()
                            .ghost()
                            .child(Icon::new(Glyph::RotateCcw).size(px(12.)))
                            .child(self.tr("断点修订续跑", "Amend & Resume"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.amend_and_resume_workflow_action(
                                    &sid_resume,
                                    &wid_resume,
                                    window,
                                    cx,
                                );
                            })),
                    )
                },
            )
            .into_any_element()
    }

    pub(super) fn workflow_changes(
        &self,
        scope: WorkflowScope<'_>,
        workflow: &WorkflowSnapshot,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = scope.key(&["changes"]);
        let expanded = self.transcript_ui.expanded_tools.contains(&key);
        let (added, removed, uncounted) = workflow.change_totals();
        let label = format!(
            "{} {}",
            workflow.changes.len(),
            self.tr("个文件已更改", "files changed")
        );
        div()
            .w_full()
            .min_w_0()
            .v_flex()
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgba(c.workflow_node_bg))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .min_h(px(40.))
                    .child(
                        Button::new(key.clone())
                            .ghost()
                            .small()
                            .min_w_0()
                            .accessibility_label(label.clone())
                            .tooltip(self.tr("展开或收起文件列表", "Toggle changed files"))
                            .child(
                                Icon::new(if expanded {
                                    Glyph::ChevronDown
                                } else {
                                    Glyph::ChevronRight
                                })
                                .size(px(12.)),
                            )
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_tool_expansion(&key);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(c.accent_green))
                            .child(format!("+{added}")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(c.workflow_error))
                            .child(format!("-{removed}")),
                    )
                    .when(uncounted > 0, |row| {
                        row.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(format!(
                                    "{uncounted} {}",
                                    self.tr("项未统计行数", "uncounted")
                                )),
                        )
                    })
                    .child(div().flex_1())
                    .map(|row| {
                        let conflict_matrix = workflow
                            .meta
                            .as_ref()
                            .and_then(|m| m.conflict_matrix.as_ref());
                        let already_applied_all = workflow
                            .meta
                            .as_ref()
                            .is_some_and(|m| m.changes_applied_all);
                        let worktree_count = workflow
                            .stages
                            .iter()
                            .flat_map(|st| st.nodes.iter())
                            .filter(|n| {
                                n.worktree_path
                                    .as_deref()
                                    .is_some_and(|p| !p.trim().is_empty())
                            })
                            .count();
                        let sid_act = scope.session.to_string();
                        let wid_act = workflow.id.clone();
                        let sid_res = sid_act.clone();
                        let wid_res = wid_act.clone();
                        let row = if let Some(matrix) = conflict_matrix.filter(|m| m.checked) {
                            let (badge_txt, badge_fg) = if matrix.clean_atomic_apply {
                                (
                                    self.tr("零冲突 · 可原子合入", "Clean · Atomic ready")
                                        .to_string(),
                                    rgb(c.accent_green),
                                )
                            } else {
                                let n = matrix
                                    .conflicting_files
                                    .len()
                                    .max(matrix.pairs.len())
                                    .max(1);
                                (
                                    if self.language == Language::Chinese {
                                        format!("{n} 处重叠冲突")
                                    } else {
                                        format!("{n} overlap(s)")
                                    },
                                    rgb(c.workflow_error),
                                )
                            };
                            let row = row.child(
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                                    .text_size(px(11.))
                                    .text_color(badge_fg)
                                    .child(badge_txt),
                            );
                            if !matrix.clean_atomic_apply
                                && workflow.status != Status::Running
                                && sid_res == self.session.id
                            {
                                row.child(
                                    Button::new(format!(
                                        "workflow-resolve-conflicts-{}",
                                        workflow.id
                                    ))
                                    .ghost()
                                    .small()
                                    .child(Icon::new(Glyph::GitCompareArrows).size(px(12.)))
                                    .child(self.tr("消解冲突", "Resolve"))
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.prepare_workflow_conflict_resolver_draft(
                                                &sid_res, &wid_res, window, cx,
                                            );
                                        },
                                    )),
                                )
                            } else {
                                row
                            }
                        } else {
                            row
                        };
                        if worktree_count > 0 && workflow.status != Status::Running {
                            let clean_ok = conflict_matrix
                                .map(|m| !m.checked || m.clean_atomic_apply)
                                .unwrap_or(true);
                            let apply_lbl = if already_applied_all {
                                self.tr("已合入", "Applied")
                            } else {
                                self.tr("一键合入", "Apply All")
                            };
                            row.child(
                                Button::new(format!("workflow-apply-all-{}", workflow.id))
                                    .ghost()
                                    .small()
                                    .disabled(already_applied_all || !clean_ok)
                                    .child(Icon::new(Glyph::Check).size(px(12.)))
                                    .child(apply_lbl)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_all_workflow_changes_action(
                                            &sid_act, &wid_act, cx,
                                        );
                                    })),
                            )
                        } else {
                            row
                        }
                    })
                    .map(|row| {
                        let already_undone =
                            workflow.meta.as_ref().is_some_and(|m| m.changes_undone);
                        let has_reversible_patch = workflow.stages.iter().any(|st| {
                            st.nodes.iter().any(|n| {
                                n.worktree_path
                                    .as_deref()
                                    .is_some_and(|p| !p.trim().is_empty())
                                    || n.patch_preview
                                        .as_deref()
                                        .is_some_and(|p| !p.trim().is_empty())
                            })
                        });
                        let can_undo = workflow.status != Status::Running
                            && !already_undone
                            && has_reversible_patch;
                        let undo_sid = scope.session.to_string();
                        let undo_wid = workflow.id.clone();
                        let btn_text = if already_undone {
                            self.tr("已撤销", "Undone")
                        } else {
                            self.tr("撤销", "Undo")
                        };
                        let tooltip_text = if already_undone {
                            self.tr(
                                "该工作流的补丁变更已撤销",
                                "Workflow changes already undone",
                            )
                        } else if can_undo {
                            self.tr(
                                "在主工作区逆向回滚此工作流应用的补丁",
                                "Reverse patches from this workflow in the main workspace",
                            )
                        } else {
                            self.tr(
                                "工作流运行中或无独立 Worktree 补丁可回滚",
                                "Workflow still running or no reversible worktree patch recorded",
                            )
                        };
                        row.child(
                            Button::new(format!("workflow-undo-{}", workflow.id))
                                .ghost()
                                .small()
                                .disabled(!can_undo)
                                .child(Icon::new(Glyph::Undo2).size(px(12.)))
                                .child(btn_text)
                                .tooltip(tooltip_text)
                                .accessibility_label(btn_text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.undo_workflow_changes_action(&undo_sid, &undo_wid, cx);
                                })),
                        )
                    }),
            )
            .when(expanded, |view| {
                view.child(div().v_flex().px_3().pb_3().gap_2().children(
                    workflow.changes.iter().map(|file| {
                        div()
                            .h_flex()
                            .items_start()
                            .gap_2()
                            .child(Icon::new(Glyph::File).size(px(14.)))
                            .child(div().flex_1().min_w_0().child(file.path.clone()))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(match (file.added, file.removed) {
                                        (Some(a), Some(r)) => format!("+{a} -{r}"),
                                        _ => self.tr("未统计行数", "Uncounted").into(),
                                    }),
                            )
                    }),
                ))
            })
            .into_any_element()
    }
}
