use super::*;
use cnx_runtime::workflow::{Node, NodeKind, Stage, Status, WorkflowSnapshot};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;

mod badges;
pub(crate) mod chevron;
pub(crate) mod entrance;
mod nodes;
mod roster_more;
mod timeline;
#[cfg(test)]
use badges::avatar_slot;
use badges::node_status_mark;
pub(crate) use badges::{role_badge, roster_tally, stage_marker, status_color, tally_item};
use entrance::{pill_delay, WorkflowEntrance};

/// Persisted disclosure belongs to a chat across transcript and detail surfaces.
#[derive(Clone, Copy)]
pub(super) struct WorkflowScope<'a> {
    pub session: &'a str,
    pub workflow: &'a str,
}
impl WorkflowScope<'_> {
    pub(super) fn key(self, parts: &[&str]) -> String {
        let mut key = String::from("workflow-v2:");
        // Length prefixes prevent IDs containing separators from colliding.
        for part in [self.session, self.workflow]
            .into_iter()
            .chain(parts.iter().copied())
        {
            use std::fmt::Write;
            write!(key, "{}:{part}", part.len()).expect("write to String");
        }
        key
    }
}

pub(super) fn migrate_disclosure_keys(
    expanded_tools: &mut HashSet<String>,
    task_states: &HashMap<String, crate::task_state::TaskState>,
) {
    let mut targets: HashMap<String, Option<String>> = HashMap::new();
    let mut register = |legacy: String, qualified: String| {
        if !expanded_tools.contains(&legacy) {
            return;
        }
        targets
            .entry(legacy)
            .and_modify(|target| {
                if target.as_ref() != Some(&qualified) {
                    *target = None;
                }
            })
            .or_insert(Some(qualified));
    };
    for (session, state) in task_states {
        for workflow in &state.workflows {
            let scope = WorkflowScope {
                session,
                workflow: &workflow.id,
            };
            for kind in ["collapse", "delivery", "changes"] {
                register(
                    format!("workflow-{kind}-{}", workflow.id),
                    scope.key(&[kind]),
                );
            }
            for stage in &workflow.stages {
                for node in &stage.nodes {
                    register(
                        format!("workflow-node-{}-{}-{}", workflow.id, stage.id, node.id),
                        scope.key(&["node", &stage.id, &node.id]),
                    );
                }
            }
        }
    }
    for (legacy, target) in targets {
        // Consume recognized old keys once, so a later collapse stays collapsed.
        expanded_tools.remove(&legacy);
        if let Some(target) = target {
            expanded_tools.insert(target);
        }
    }
}

/// Only restore legacy disclosure keys when they identify a single target.
/// Shared legacy IDs cannot be attributed to a particular chat safely.
#[allow(dead_code)]
pub(super) fn migrate_disclosures(saved: &mut desktop_state::SavedDesktop) {
    migrate_disclosure_keys(&mut saved.expanded_tools, &saved.task_states);
}

pub(super) fn status_label(status: Status, chinese: bool) -> &'static str {
    match (status, chinese) {
        (Status::Waiting, true) => "等待中",
        (Status::Waiting, false) => "Waiting",
        (Status::Running, true) => "运行中",
        (Status::Running, false) => "Running",
        (Status::Completed, true) => "已完成",
        (Status::Completed, false) => "Completed",
        (Status::Failed, true) => "失败",
        (Status::Failed, false) => "Failed",
        (Status::Interrupted, true) => "已中断",
        (Status::Interrupted, false) => "Interrupted",
    }
}

pub(super) fn workflow_status_label(status: Status, chinese: bool) -> &'static str {
    match (status, chinese) {
        (Status::Waiting, true) => "工作流已启动",
        (Status::Waiting, false) => "Workflow started",
        (Status::Running, true) => "工作流运行中",
        (Status::Running, false) => "Workflow running",
        (Status::Completed, true) => "工作流已完成",
        (Status::Completed, false) => "Workflow completed",
        (Status::Failed, true) => "工作流出错",
        (Status::Failed, false) => "Workflow errored",
        (Status::Interrupted, true) => "工作流已停止",
        (Status::Interrupted, false) => "Workflow stopped",
    }
}

/// The digest card itself is interactive only when the stage rail exists.
fn digest_pointer_toggles(has_rail: bool, keyboard_click: bool) -> bool {
    has_rail && !keyboard_click
}

/// Enter/Space activate the card only while the card itself owns focus.
/// Descendant controls keep their own keyboard activation.
fn digest_key_toggles(
    has_rail: bool,
    card_focused: bool,
    key: &str,
    modifiers_modified: bool,
) -> bool {
    has_rail && card_focused && !modifiers_modified && matches!(key, "enter" | "space")
}

/// Match the reference `focus-visible:ring-2 ring-ring/40`: a neutral 2px
/// band outside the card, never the warning colour and never a replacement
/// surface fill. The ring token itself is already light/dark aware.
pub(super) fn digest_focus_ring(ring: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(0.), ring.alpha(ring.a * 0.4))
        .blur_radius(px(0.))
        .spread_radius(px(2.))]
}

const WORKFLOW_STAGE_HEADING_HEIGHT: f32 = 24.;
const WORKFLOW_STAGE_TO_PILL_GAP: f32 = 8.;
const WORKFLOW_AGENT_PILL_HEIGHT: f32 = 32.;
const WORKFLOW_AGENT_PILL_PADDING_LEFT: f32 = 8.;
const WORKFLOW_AGENT_PILL_PADDING_RIGHT: f32 = 10.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct WorkflowStageGeometry {
    heading_height: f32,
    stage_to_pill_gap: f32,
    agent_pill_height: f32,
    agent_pill_padding_left: f32,
    agent_pill_padding_right: f32,
}

fn workflow_stage_geometry() -> WorkflowStageGeometry {
    WorkflowStageGeometry {
        heading_height: WORKFLOW_STAGE_HEADING_HEIGHT,
        stage_to_pill_gap: WORKFLOW_STAGE_TO_PILL_GAP,
        agent_pill_height: WORKFLOW_AGENT_PILL_HEIGHT,
        agent_pill_padding_left: WORKFLOW_AGENT_PILL_PADDING_LEFT,
        agent_pill_padding_right: WORKFLOW_AGENT_PILL_PADDING_RIGHT,
    }
}

fn node_has_detail(node: &Node) -> bool {
    !node.detail.trim().is_empty()
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct StageRoster {
    pub pinned: Vec<usize>,
    pub rest: Vec<usize>,
    pub deck: Vec<usize>,
    pub failed: usize,
}

impl StageRoster {
    fn visible_indexes(&self, expanded: bool) -> Vec<usize> {
        let mut indexes = self.pinned.clone();
        if expanded {
            indexes.extend_from_slice(&self.rest);
        }
        indexes
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeSurface {
    Timeline,
    Pane,
    Roll,
}

pub(super) fn stage_roster(nodes: &[Node]) -> Option<StageRoster> {
    if nodes.len() <= 6 {
        return None;
    }
    let mut priority: Vec<_> = (0..nodes.len()).collect();
    priority.sort_by_key(|&index| match nodes[index].status {
        Status::Running => 0,
        Status::Failed => 1,
        _ => 2,
    });
    let pinned = priority[..5].to_vec();
    let rest: Vec<_> = (0..nodes.len())
        .filter(|index| !pinned.contains(index))
        .collect();
    let mut deck = rest.clone();
    deck.sort_by_key(|&index| match nodes[index].status {
        Status::Failed => 0,
        Status::Running => 1,
        Status::Waiting | Status::Interrupted => 2,
        Status::Completed => 3,
    });
    deck.truncate(3);
    let failed = rest
        .iter()
        .filter(|&&index| nodes[index].status == Status::Failed)
        .count();
    Some(StageRoster {
        pinned,
        rest,
        deck,
        failed,
    })
}

impl PiDesktopApp {
    fn workflow_card_focus(&self, key: String, cx: &mut Context<Self>) -> FocusHandle {
        self.scroll_ui
            .workflow_card_focus
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    pub(super) fn workflow_card(
        &self,
        workflow: &WorkflowSnapshot,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_workflow_card(&self.session.id, workflow, c, cx)
    }

    fn render_workflow_card(
        &self,
        origin_session_id: &str,
        workflow: &WorkflowSnapshot,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let workflow_id = workflow.id.clone();
        let session_id = origin_session_id.to_owned();
        let scope = WorkflowScope {
            session: origin_session_id,
            workflow: &workflow.id,
        };
        let chinese = self.language == Language::Chinese;
        let collapse_key = scope.key(&["collapse"]);
        let collapsed = self.transcript_ui.expanded_tools.contains(&collapse_key);
        let card_collapse_key = collapse_key.clone();
        let has_rail = !workflow.stages.is_empty();
        let card_focus =
            has_rail.then(|| self.workflow_card_focus(scope.key(&["card-focus", "chat"]), cx));
        let summary = format!(
            "{} · {}",
            workflow_status_label(workflow.status, chinese),
            workflow.title
        );
        let border: Hsla = rgba(c.settings_border).into();
        let mut card = div()
            .id(scope.key(&["card", "chat"]))
            .w_full()
            .min_w_0()
            .v_flex()
            .gap_1()
            .px(px(14.))
            .pt(px(6.))
            .pb(px(8.))
            .rounded(px(12.))
            .border_1()
            .border_color(border.alpha(border.a * 0.7))
            .bg(rgb(c.workflow_bg))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        // The reference header is ordinary content, not a
                        // second collapse control. With a rail, blank header
                        // space bubbles to the card; without one there is no
                        // card toggle at all.
                        div()
                            .h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .text_size(px(14.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(
                                Icon::new(Glyph::Workflow)
                                    .size(px(16.))
                                    .text_color(rgba(c.foreground_subtle)),
                            )
                            // The digest header names the run status once; the
                            // reference call passes neither a status slot nor a
                            // second toggle to WorkflowCardHeader.
                            .child(workflow_status_label(workflow.status, chinese)),
                    )
                    .child(
                        div()
                            .min_w(px(80.))
                            .flex_1()
                            .truncate()
                            .text_size(px(14.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(workflow.title.clone()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .ml_auto()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_shrink_1()
                                    .truncate()
                                    .text_size(px(14.))
                                    .text_color(rgba(c.foreground_subtlest))
                                    .child(format!(
                                        "{} {} · {} {} · {}",
                                        workflow.stages.len(),
                                        self.tr("个阶段", "stages"),
                                        workflow.running_agents(),
                                        self.tr("个子代理工作中", "agents running"),
                                        workflow.model
                                    )),
                            )
                            .when(workflow.status == Status::Running, |actions| {
                                let workflow_id = workflow.id.clone();
                                let stop_state = if origin_session_id == self.session.id {
                                    self.workflow_controls.stopping(&workflow.id)
                                } else {
                                    None
                                };
                                let stop_label = if stop_state == Some(true) {
                                    self.tr("正在停止…", "Stopping…")
                                } else {
                                    self.tr("停止工作流", "Stop workflow")
                                };
                                actions.child(
                                    Button::new(format!("workflow-stop-{}", workflow.id))
                                        .ghost()
                                        .small()
                                        .w(px(28.))
                                        .h(px(28.))
                                        .disabled(stop_state != Some(false))
                                        .tooltip(stop_label)
                                        .accessibility_label(stop_label)
                                        .child(
                                            div()
                                                .size(px(11.))
                                                .rounded(px(2.))
                                                .bg(rgb(c.text_primary)),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.stop_workflow(workflow_id.clone(), cx);
                                            cx.stop_propagation();
                                        })),
                                )
                            })
                            .map(|actions| {
                                let cfg_key = scope.key(&["configure"]);
                                let cfg_active =
                                    self.transcript_ui.expanded_tools.contains(&cfg_key);
                                actions
                                    .child(
                                        Button::new(format!("workflow-configure-{}", workflow.id))
                                            .ghost()
                                            .small()
                                            .w(px(28.))
                                            .h(px(28.))
                                            .selected(cfg_active)
                                            .tooltip(
                                                self.tr("配置并发与模型策略", "Configure workflow"),
                                            )
                                            .accessibility_label(
                                                self.tr("配置工作流", "Configure workflow"),
                                            )
                                            .child(
                                                Icon::new(Glyph::SlidersHorizontal).size(px(14.)),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_tool_expansion(&cfg_key);
                                                cx.notify();
                                                cx.stop_propagation();
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("workflow-expand-{}", workflow.id))
                                            .ghost()
                                            .small()
                                            .w(px(28.))
                                            .h(px(28.))
                                            .tooltip(self.tr("展开工作流", "Expand workflow"))
                                            .accessibility_label(
                                                self.tr("展开工作流", "Expand workflow"),
                                            )
                                            .child(Icon::new(Glyph::Maximize2).size(px(14.)))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_workflow_pane(
                                                    &session_id,
                                                    &workflow_id,
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            })),
                                    )
                            }),
                    ),
            )
            .when(has_rail, |card| {
                let focus = card_focus
                    .as_ref()
                    .expect("rail cards have a focus handle")
                    .clone();
                let key = card_collapse_key.clone();
                let click_key = key.clone();
                let focus_ring = cx.theme().ring;
                card.track_focus(&focus)
                    .role(Role::Button)
                    .aria_label(summary.clone())
                    .aria_expanded(!collapsed)
                    .cursor_pointer()
                    .focus_visible(move |style| style.shadow(digest_focus_ring(focus_ring)))
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        if digest_pointer_toggles(has_rail, event.is_keyboard()) {
                            this.toggle_tool_expansion(&click_key);
                            cx.notify();
                        }
                    }))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            let stroke = &event.keystroke;
                            if digest_key_toggles(
                                has_rail,
                                focus.is_focused(window),
                                &stroke.key,
                                stroke.modifiers.modified(),
                            ) {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.toggle_tool_expansion(&key);
                                cx.notify();
                            }
                        },
                    ))
            });
        // The digest always keeps its stage rail visible. Collapsing hides only
        // node rows, so progress and deliverables remain available during a run.
        if !workflow.stages.is_empty() {
            card = card.child(self.workflow_timeline(scope, workflow, !collapsed, c, cx));
        }
        if !workflow.delivery.is_empty() {
            let key = scope.key(&["delivery"]);
            let expanded = self.transcript_ui.expanded_tools.contains(&key);
            card = card
                .child(
                    crate::workbench::action(
                        key.clone(),
                        self.tr("交付看板", "Deliverables"),
                        Glyph::SquareKanban,
                    )
                    .w(px(112.))
                    .h(px(32.))
                    .bg(rgba(c.workflow_node_bg))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_tool_expansion(&key);
                        cx.stop_propagation();
                        cx.notify();
                    })),
                )
                .when(expanded, |card| {
                    let content_key = scope.key(&["delivery-content"]);
                    card.child(
                        div()
                            .id(scope.key(&["delivery-scroll"]))
                            .w_full()
                            .p_2()
                            .max_h(px(160.))
                            .min_w_0()
                            .overflow_y_scroll()
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(gpui_kit::base::SelectableText::new(
                                content_key,
                                workflow.delivery.clone(),
                            )),
                    )
                });
        }
        let configure_open = self
            .transcript_ui
            .expanded_tools
            .contains(&scope.key(&["configure"]));
        div()
            .w_full()
            .min_w_0()
            .v_flex()
            .gap_3()
            .child(card)
            .when(configure_open, |column| {
                column.child(self.workflow_configure_bar(scope, workflow, c, cx))
            })
            .when(!workflow.changes.is_empty(), |column| {
                column.child(self.workflow_changes(scope, workflow, c, cx))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod visual_identity_tests {
    use cnx_runtime::workflow::{Node, NodeKind, Status};

    use super::{
        avatar_slot, digest_focus_ring, digest_key_toggles, digest_pointer_toggles,
        workflow_stage_geometry, WorkflowScope,
    };

    #[test]
    fn legacy_disclosure_migrates_once_without_cross_chat_attribution() {
        let workflow: super::WorkflowSnapshot = serde_json::from_str(include_str!(
            "../../../scripts/visual_parity/fixtures/multi-agent.json"
        ))
        .unwrap();
        let state = crate::task_state::TaskState {
            workflows: vec![workflow.clone()],
            ..Default::default()
        };
        let mut saved = crate::desktop_state::SavedDesktop::default();
        saved.task_states.insert("a".into(), state.clone());
        let legacy = format!("workflow-delivery-{}", workflow.id);
        let qualified = WorkflowScope {
            session: "a",
            workflow: &workflow.id,
        }
        .key(&["delivery"]);
        saved.expanded_tools.insert(legacy.clone());
        saved.expanded_tools.insert("unrelated-tool".into());
        super::migrate_disclosures(&mut saved);
        assert!(saved.expanded_tools.contains(&qualified));
        assert!(!saved.expanded_tools.contains(&legacy));
        saved.expanded_tools.remove(&qualified);
        super::migrate_disclosures(&mut saved);
        assert!(!saved.expanded_tools.contains(&qualified));
        saved.task_states.insert("b".into(), state);
        saved.expanded_tools.insert(legacy.clone());
        super::migrate_disclosures(&mut saved);
        assert_eq!(
            saved.expanded_tools,
            std::collections::HashSet::from(["unrelated-tool".into()])
        );
    }

    #[test]
    fn disclosure_keys_isolate_chats_and_ambiguous_ids() {
        let a = WorkflowScope {
            session: "chat-a",
            workflow: "w",
        };
        let b = WorkflowScope {
            session: "chat-b",
            workflow: "w",
        };
        for parts in [
            vec!["collapse"],
            vec!["delivery"],
            vec!["changes"],
            vec!["node", "stage", "agent"],
            vec!["roster", "stage"],
        ] {
            assert_ne!(a.key(&parts), b.key(&parts));
        }
        assert_ne!(a.key(&["node", "a-b", "c"]), a.key(&["node", "a", "b-c"]));
        assert_ne!(a.key(&["node", "a", "b"]), a.key(&["node", "ab"]));
    }

    #[test]
    fn executor_identity_is_independent_of_label_and_wraps_palette() {
        assert_eq!(avatar_slot(Some(10), "worker"), 1);
        assert_eq!(avatar_slot(Some(10), "renamed"), 1);
        assert_eq!(avatar_slot(Some(-1), "worker"), 8);
    }

    #[test]
    fn fallback_hashes_unicode_codepoints() {
        assert_eq!(avatar_slot(None, "A"), 2);
        assert_eq!(avatar_slot(None, "😀"), 1);
        assert_eq!(avatar_slot(None, ""), 0);
    }

    #[test]
    fn static_nodes_are_inert_and_large_rosters_keep_five_pinned_rows() {
        let workflow: super::WorkflowSnapshot = serde_json::from_str(include_str!(
            "../../../scripts/visual_parity/fixtures/multi-agent.json"
        ))
        .unwrap();
        assert!(super::node_has_detail(&workflow.stages[0].nodes[0]));
        assert!(!super::node_has_detail(&workflow.stages[0].nodes[1]));
        let mut whitespace = workflow.stages[0].nodes[0].clone();
        whitespace.detail = " \n\t ".into();
        assert!(!super::node_has_detail(&whitespace));

        let mut nodes = Vec::new();
        for (index, status) in [
            Status::Failed,
            Status::Running,
            Status::Completed,
            Status::Waiting,
            Status::Completed,
            Status::Completed,
            Status::Completed,
        ]
        .into_iter()
        .enumerate()
        {
            nodes.push(Node {
                id: format!("node-{index}"),
                label: format!("node {index}"),
                kind: NodeKind::Agent,
                avatar_index: Some(index as i32),
                status,
                detail: String::new(),
                worktree_path: None,
                branch_name: None,
                diff_stat: None,
                patch_preview: None,
                test_summary: None,
                model_id: None,
                worker_id: None,
            });
        }
        let roster = super::stage_roster(&nodes).expect("seven nodes use the roster");
        assert_eq!(roster.pinned, vec![1, 0, 2, 3, 4]);
        assert_eq!(roster.rest, vec![5, 6]);
        assert_eq!(roster.deck, vec![5, 6]);
        assert_eq!(roster.failed, 0);
        assert_eq!(roster.visible_indexes(false), vec![1, 0, 2, 3, 4]);
        assert_eq!(roster.visible_indexes(true), vec![1, 0, 2, 3, 4, 5, 6]);
        assert!(super::stage_roster(&[]).is_none());
        assert!(super::stage_roster(&nodes[..6]).is_none());
    }

    #[test]
    fn roster_pins_running_before_failures_and_counts_hidden_failures() {
        let mut nodes: Vec<_> = (0..9)
            .map(|index| Node {
                id: format!("node-{index}"),
                label: "worker".into(),
                kind: NodeKind::Agent,
                avatar_index: None,
                status: Status::Completed,
                detail: String::new(),
                worktree_path: None,
                branch_name: None,
                diff_stat: None,
                patch_preview: None,
                test_summary: None,
                model_id: None,
                worker_id: None,
            })
            .collect();
        nodes[0].status = Status::Waiting;
        for node in &mut nodes[2..8] {
            node.status = Status::Failed;
        }
        nodes[8].status = Status::Running;
        let roster = super::stage_roster(&nodes).unwrap();
        assert_eq!(roster.pinned, vec![8, 2, 3, 4, 5]);
        assert_eq!(roster.rest, vec![0, 1, 6, 7]);
        assert_eq!(roster.deck, vec![6, 7, 0]);
        assert_eq!(roster.failed, 2);
        let mut all = roster.visible_indexes(true);
        all.sort_unstable();
        assert_eq!(all, (0..nodes.len()).collect::<Vec<_>>());
    }

    #[test]
    fn digest_click_toggles_only_blank_rail_cards() {
        assert!(digest_pointer_toggles(true, false));
        assert!(!digest_pointer_toggles(false, false));
        // Keyboard-generated clicks belong to the focused control, not the card.
        assert!(!digest_pointer_toggles(true, true));
    }

    #[test]
    fn digest_focus_ring_is_a_neutral_two_pixel_band() {
        let ring: super::Hsla = super::rgba(0x80808026).into();
        let shadows = digest_focus_ring(ring);
        assert_eq!(shadows.len(), 1);
        assert_eq!(shadows[0].blur_radius, super::px(0.));
        assert_eq!(shadows[0].spread_radius, super::px(2.));
        assert!((shadows[0].color.a - ring.a * 0.4).abs() < f32::EPSILON);
        assert!(!shadows[0].inset);
    }

    #[test]
    fn digest_keyboard_activation_requires_card_focus() {
        assert!(digest_key_toggles(true, true, "enter", false));
        assert!(digest_key_toggles(true, true, "space", false));
        assert!(!digest_key_toggles(true, false, "enter", false));
        assert!(!digest_key_toggles(true, false, "space", false));
        assert!(!digest_key_toggles(false, true, "enter", false));
        assert!(!digest_key_toggles(true, true, "enter", true));
        assert!(!digest_key_toggles(true, true, "space", true));
        assert!(!digest_key_toggles(true, true, "tab", false));
    }

    #[test]
    fn workflow_stage_geometry_matches_pi_reference() {
        assert_eq!(
            workflow_stage_geometry(),
            super::WorkflowStageGeometry {
                heading_height: 24.,
                stage_to_pill_gap: 8.,
                agent_pill_height: 32.,
                agent_pill_padding_left: 8.,
                agent_pill_padding_right: 10.,
            }
        );
    }
}
