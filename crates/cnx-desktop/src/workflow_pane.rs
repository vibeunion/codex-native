use super::*;
use crate::workbench::icon_button;
use crate::workflow_view::{
    chevron::{ChevronKind, WorkflowChevron},
    digest_focus_ring,
    entrance::{roll_delay, WorkflowEntrance},
    role_badge, stage_marker, stage_roster, status_color, status_label, tally_item,
    workflow_status_label, NodeSurface, WorkflowScope,
};
use cnx_runtime::workflow::{
    SavedWorkflowSpec, Stage, Status, WorkflowArtifact, WorkflowArtifactKind, WorkflowSnapshot,
};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::prelude::FluentBuilder;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

mod roster_meter;

const SAVED_TEMPLATES_DISCLOSURE_KEY: &str = "workflow-pane:saved-templates";

// Browser-owned smooth-scroll timing is approximated like the digest camera.
const LANDING_TRAVEL: Duration = Duration::from_millis(300);

#[derive(Default)]
struct PhaseLanding {
    stage_id: Option<String>,
    motion: Option<LandingMotion>,
}

struct LandingMotion {
    from: f32,
    to: f32,
    started: Instant,
}

impl PhaseLanding {
    fn request(&mut self, stage_id: &str) {
        self.stage_id = Some(stage_id.to_owned());
        self.motion = None;
    }

    fn cancel(&mut self) {
        self.stage_id = None;
        self.motion = None;
    }

    fn on_scroll(&mut self, delta: gpui::Point<Pixels>) {
        if delta.x != px(0.) || delta.y != px(0.) {
            self.cancel();
        }
    }

    fn sync(&mut self, stages: &[Stage]) {
        if self
            .stage_id
            .as_ref()
            .is_some_and(|id| !stages.iter().any(|stage| &stage.id == id))
        {
            self.cancel();
        }
    }

    fn advance(
        &mut self,
        current: f32,
        target: Option<f32>,
        maximum: f32,
        reduced_motion: bool,
        now: Instant,
    ) -> Option<f32> {
        self.stage_id.as_ref()?;
        if !maximum.is_finite() || !current.is_finite() {
            return None;
        }
        let maximum = maximum.max(0.);
        if self.motion.is_none() {
            let target = target.filter(|target| target.is_finite())?;
            self.motion = Some(LandingMotion {
                from: current.clamp(0., maximum),
                to: target.clamp(0., maximum),
                started: now,
            });
        }
        let motion = self
            .motion
            .as_ref()
            .expect("landing motion was initialized");
        let elapsed = now.saturating_duration_since(motion.started);
        if reduced_motion || elapsed >= LANDING_TRAVEL || (motion.to - motion.from).abs() < 0.5 {
            let top = motion.to.clamp(0., maximum);
            self.cancel();
            return Some(top);
        }
        let ease = gpui_kit::base::animation::cubic_bezier(0.22, 0.61, 0.36, 1.);
        let progress = ease(elapsed.as_secs_f32() / LANDING_TRAVEL.as_secs_f32());
        Some((motion.from + (motion.to - motion.from) * progress).clamp(0., maximum))
    }
}

const ATTENTION_ORDER: [Status; 5] = [
    Status::Failed,
    Status::Running,
    Status::Waiting,
    Status::Interrupted,
    Status::Completed,
];

#[derive(Default)]
pub(super) struct PhaseState {
    pub open: HashSet<String>,
    pub listed: HashSet<String>,
    running: HashSet<String>,
}

impl PhaseState {
    fn sync(&mut self, stages: &[Stage]) {
        let running: HashSet<_> = stages
            .iter()
            .filter(|stage| stage.status == Status::Running)
            .map(|stage| stage.id.clone())
            .collect();
        if self.running != running {
            self.open.extend(running.iter().cloned());
            self.running = running;
        }
        self.open
            .retain(|id| stages.iter().any(|stage| &stage.id == id));
        self.listed
            .retain(|id| stages.iter().any(|stage| &stage.id == id));
    }

    fn land(&mut self, stages: &[Stage], stage_id: &str) -> Option<usize> {
        let index = stages.iter().position(|stage| stage.id == stage_id)?;
        self.open.insert(stage_id.to_owned());
        self.listed.insert(stage_id.to_owned());
        Some(index)
    }

    pub fn toggle_listed(&mut self, stage_id: &str) {
        toggle(&mut self.listed, stage_id);
    }
}

fn toggle(set: &mut HashSet<String>, id: &str) {
    if !set.remove(id) {
        set.insert(id.to_owned());
    }
}

pub(super) struct WorkflowPane {
    pub session_id: String,
    pub workflow_id: String,
    pub phases: PhaseState,
    scroll: ScrollHandle,
    landing: Rc<RefCell<PhaseLanding>>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
}

fn groups(stage: &Stage, indexes: &[usize]) -> Vec<(Status, Vec<usize>)> {
    ATTENTION_ORDER
        .into_iter()
        .filter_map(|status| {
            let nodes: Vec<_> = indexes
                .iter()
                .copied()
                .filter(|&index| stage.nodes[index].status == status)
                .collect();
            (!nodes.is_empty()).then_some((status, nodes))
        })
        .collect()
}

fn roll_frame() -> Div {
    div()
        .w_full()
        .min_w_0()
        .grid()
        .grid_cols(2)
        .gap_x(px(8.))
        .pt(px(2.))
}

fn roll_heading_frame(first: bool) -> Div {
    div()
        .col_span(2)
        .mt(px(if first { 0. } else { 4. }))
        .h_flex()
        .items_center()
        .h(px(22.))
        .gap(px(5.))
        .pl(px(4.))
}

impl PiDesktopApp {
    pub(super) fn workflow_pane_active(&self) -> bool {
        !self.settings_ui.show_settings
            && self.sidebar.selected_nav == "chat"
            && self
                .workflow_pane
                .as_ref()
                .is_some_and(|pane| pane.session_id == self.session.id)
    }

    pub(super) fn sync_workflow_pane(&mut self) {
        if let Some(pane) = self.workflow_pane.as_mut() {
            if let Some(workflow) = self.task_states.get(&pane.session_id).and_then(|state| {
                state
                    .workflows
                    .iter()
                    .find(|workflow| workflow.id == pane.workflow_id)
            }) {
                pane.phases.sync(&workflow.stages);
                pane.landing.borrow_mut().sync(&workflow.stages);
            } else {
                pane.landing.borrow_mut().cancel();
            }
        }
    }

    pub(super) fn open_workflow_pane(
        &mut self,
        session_id: &str,
        workflow_id: &str,
        stage_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workflow) = self.task_states.get(session_id).and_then(|state| {
            state
                .workflows
                .iter()
                .find(|workflow| workflow.id == workflow_id)
        }) else {
            return;
        };
        if session_id != self.session.id {
            return;
        }
        let same_run = self
            .workflow_pane
            .as_ref()
            .is_some_and(|pane| pane.session_id == session_id && pane.workflow_id == workflow_id);
        if !same_run {
            let return_focus = self
                .workflow_pane
                .as_ref()
                .and_then(|pane| pane.return_focus.clone())
                .or_else(|| window.focused(cx));
            self.workflow_pane = Some(WorkflowPane {
                session_id: session_id.to_owned(),
                workflow_id: workflow_id.to_owned(),
                phases: PhaseState::default(),
                scroll: ScrollHandle::new(),
                landing: Rc::default(),
                focus: cx.focus_handle(),
                return_focus,
            });
        }
        let pane = self.workflow_pane.as_mut().expect("pane was initialized");
        pane.phases.sync(&workflow.stages);
        if let Some(id) = stage_id.filter(|id| pane.phases.land(&workflow.stages, id).is_some()) {
            pane.landing.borrow_mut().request(id);
        }
        pane.focus.focus(window, cx);
        self.review_ui.review_visible = false;
        self.sidebar.selected_nav = "chat";
        self.settings_ui.show_settings = false;
        cx.notify();
    }

    pub(super) fn close_workflow_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.workflow_pane.take() {
            pane.return_focus
                .unwrap_or_else(|| self.scroll_ui.root_focus.clone())
                .focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn apply_workflow_amendment_action(
        &mut self,
        session_id: &str,
        workflow_id: &str,
        max_concurrency: usize,
        model_tier_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let clamped_cap = max_concurrency.clamp(1, 5);
        let normalized_tier = model_tier_override
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| matches!(s.as_str(), "fast" | "strong"));
        if session_id == self.session.id {
            let _ = self.workflow_controls.amend(
                workflow_id,
                cnx_runtime::WorkflowRuntimeAmendment {
                    max_concurrency: clamped_cap,
                    model_tier_override: normalized_tier.clone(),
                },
            );
        }
        if let Some(state) = self.task_states.get_mut(session_id) {
            if let Some(wf) = state.workflows.iter_mut().find(|w| w.id == workflow_id) {
                let meta = wf
                    .meta
                    .get_or_insert_with(cnx_runtime::workflow::WorkflowRunMeta::default);
                meta.max_concurrency = Some(clamped_cap);
                meta.model_tier_override = normalized_tier.clone();
                wf.revision = wf.revision.saturating_add(1);
            }
        }
        let tier_desc = normalized_tier.as_deref().unwrap_or("inherit");
        self.status_message = if self.language == Language::Chinese {
            format!("工作流策略已更新：并发 {clamped_cap}x · 模型层级 {tier_desc}")
        } else {
            format!("Updated workflow policy: {clamped_cap}x concurrency · tier {tier_desc}")
        };
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn apply_all_workflow_changes_action(
        &mut self,
        session_id: &str,
        workflow_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(workflow) = self
            .task_states
            .get(session_id)
            .and_then(|s| s.workflows.iter().find(|w| w.id == workflow_id))
            .cloned()
        else {
            return;
        };
        if workflow.status == Status::Running {
            return;
        }
        let worktrees: Vec<PathBuf> = workflow
            .stages
            .iter()
            .flat_map(|st| st.nodes.iter())
            .filter_map(|n| {
                n.worktree_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            })
            .collect();
        if worktrees.is_empty() {
            return;
        }
        let main_ws = self.active_workspace_dir();
        let sid_owned = session_id.to_string();
        let wid_owned = workflow_id.to_string();
        self.run_error = None;
        let task = self.runtime.spawn(async move {
            cnx_runtime::apply_all_swarm_worktree_patches_atomic(&main_ws, &worktrees).await
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        if let Some(state) = this.task_states.get_mut(&sid_owned) {
                            if let Some(wf) =
                                state.workflows.iter_mut().find(|w| w.id == wid_owned)
                            {
                                let meta = wf.meta.get_or_insert_with(
                                    cnx_runtime::workflow::WorkflowRunMeta::default,
                                );
                                meta.changes_applied_all = true;
                                meta.changes_undone = false;
                                wf.revision = wf.revision.saturating_add(1);
                            }
                        }
                        this.review_ui.review_visible = true;
                        this.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                        this.status_message = msg;
                        this.persist_active_session();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.run_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.run_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn prepare_workflow_conflict_resolver_draft(
        &mut self,
        session_id: &str,
        workflow_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workflow) = self
            .task_states
            .get(session_id)
            .and_then(|s| s.workflows.iter().find(|w| w.id == workflow_id))
            .cloned()
        else {
            return;
        };
        let files_list = workflow
            .meta
            .as_ref()
            .and_then(|m| m.conflict_matrix.as_ref())
            .map(|m| m.conflicting_files.join(", "))
            .unwrap_or_default();
        let wt_summary: Vec<String> = workflow
            .stages
            .iter()
            .flat_map(|s| s.nodes.iter())
            .filter_map(|n| {
                let wt = n.worktree_path.as_deref()?;
                Some(format!("- `{}` ({}): `{wt}`", n.label, n.id))
            })
            .collect();
        let draft = if self.language == Language::Chinese {
            format!(
                "工作流 `{}` 的并行 Worktree 切片在文件 [{}] 上存在重叠冲突。请启动独立集成 Worktree 子智能体读取以下切片分支并完成无损三方合并与验证：\n{}",
                workflow.title,
                files_list,
                wt_summary.join("\n")
            )
        } else {
            format!(
                "Parallel worktree slices in workflow `{}` overlap on [{}]. Spawn an isolated integration worktree subagent to perform a clean 3-way merge and run verification across:\n{}",
                workflow.title,
                files_list,
                wt_summary.join("\n")
            )
        };
        self.input_state.update(cx, |inp, cx| {
            inp.set_value(draft.clone(), window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), draft);
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn undo_workflow_changes_action(
        &mut self,
        session_id: &str,
        workflow_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(workflow) = self
            .task_states
            .get(session_id)
            .and_then(|s| s.workflows.iter().find(|w| w.id == workflow_id))
            .cloned()
        else {
            return;
        };
        if workflow.status == Status::Running
            || workflow.meta.as_ref().is_some_and(|m| m.changes_undone)
        {
            return;
        }
        let mut sources: Vec<(Option<PathBuf>, Option<String>)> = Vec::new();
        for stage in &workflow.stages {
            for node in &stage.nodes {
                let wt = node
                    .worktree_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from);
                let patch = node
                    .patch_preview
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string);
                if wt.is_some() || patch.is_some() {
                    sources.push((wt, patch));
                }
            }
        }
        if sources.is_empty() {
            return;
        }
        // Reverse patches in LIFO worker/stage order so multi-stage layers unwind cleanly.
        sources.reverse();
        let main_ws = self.active_workspace_dir();
        let sid_owned = session_id.to_string();
        let wid_owned = workflow_id.to_string();
        self.run_error = None;
        let task = self.runtime.spawn(async move {
            let mut reversed_count = 0usize;
            for (wt_opt, patch_opt) in sources {
                let mut reversed_here = false;
                if let Some(wt_path) = wt_opt {
                    if wt_path.exists() {
                        cnx_runtime::reverse_swarm_worktree_patch(&main_ws, &wt_path).await?;
                        reversed_here = true;
                    }
                }
                if !reversed_here {
                    if let Some(patch_str) = patch_opt {
                        cnx_runtime::reverse_patch_bytes_in_workspace(
                            &main_ws,
                            patch_str.as_bytes(),
                        )
                        .await?;
                        reversed_here = true;
                    }
                }
                if reversed_here {
                    reversed_count += 1;
                }
            }
            Ok::<usize, anyhow::Error>(reversed_count)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(count)) => {
                        if let Some(state) = this.task_states.get_mut(&sid_owned) {
                            if let Some(wf) =
                                state.workflows.iter_mut().find(|w| w.id == wid_owned)
                            {
                                let meta = wf.meta.get_or_insert_with(
                                    cnx_runtime::workflow::WorkflowRunMeta::default,
                                );
                                meta.changes_undone = true;
                                wf.revision = wf.revision.saturating_add(1);
                            }
                        }
                        this.status_message = if this.language == Language::Chinese {
                            format!("已逆向撤销 {count} 个工作流切片补丁")
                        } else {
                            format!("Undid patches from {count} workflow worker(s)")
                        };
                        this.persist_active_session();
                        if this.review_ui.review_visible {
                            this.refresh_review(cx);
                        }
                    }
                    Ok(Err(err)) => {
                        this.run_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.run_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn amend_and_resume_workflow_action(
        &mut self,
        session_id: &str,
        workflow_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workflow) = self
            .task_states
            .get(session_id)
            .and_then(|s| s.workflows.iter().find(|w| w.id == workflow_id))
            .cloned()
        else {
            return;
        };
        let cache = cnx_runtime::workflow::build_imported_run_cache(&workflow);
        let amended = cnx_runtime::workflow::build_amended_delegate_arguments(&workflow, None);
        let spec_json = serde_json::to_string_pretty(&amended).unwrap_or_else(|_| "{}".into());
        let prompt = if self.language == Language::Chinese {
            format!(
                "请基于工作流 `{}` 的断点缓存（已完成 {} 个切片，待续跑/修订 {} 个切片）调用 `delegate_agents` 继续执行，你可在下方修订具体任务要求：\n```json\n{spec_json}\n```",
                cache.source_run_id, cache.completed_workers, cache.pending_or_failed_workers
            )
        } else {
            format!(
                "Amend and resume workflow `{}` from checkpoint ({} settled, {} remaining) via `delegate_agents`:\n```json\n{spec_json}\n```",
                cache.source_run_id, cache.completed_workers, cache.pending_or_failed_workers
            )
        };
        self.close_workflow_pane(window, cx);
        self.input_state.update(cx, |input, cx| {
            input.set_value(prompt.clone(), window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), prompt);
        self.status_message = self
            .tr(
                "已生成断点修订续跑草案，可在输入框调整后发送",
                "Prepared checkpoint Amend & Resume draft in Composer",
            )
            .into();
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn export_and_inspect_workflow_fixture_action(
        &mut self,
        session_id: &str,
        workflow_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(workflow) = self
            .task_states
            .get(session_id)
            .and_then(|s| s.workflows.iter().find(|w| w.id == workflow_id))
            .cloned()
        else {
            return;
        };
        let ws = self.active_workspace_dir();
        let fixture = cnx_runtime::workflow::export_snapshot_replay_fixture(&workflow, None);
        let verification = cnx_runtime::workflow::verify_workflow_replay_fixture(&fixture).ok();
        let saved_path = cnx_runtime::workflow::save_replay_fixture_to_workspace(&ws, &fixture)
            .ok()
            .map(|p| p.display().to_string());
        let verified_ok = verification.as_ref().is_some_and(|r| r.ok);
        self.status_message = if self.language == Language::Chinese {
            format!(
                "已导出回放 Fixture（校验{}）{}",
                if verified_ok {
                    "通过"
                } else {
                    "存在差异"
                },
                saved_path
                    .as_deref()
                    .map(|p| format!(": {p}"))
                    .unwrap_or_default()
            )
        } else {
            format!(
                "Exported replay fixture (verify={verified_ok}){}",
                saved_path
                    .as_deref()
                    .map(|p| format!(": {p}"))
                    .unwrap_or_default()
            )
        };
        let payload = serde_json::to_string_pretty(&serde_json::json!({
            "verified_ok": verified_ok,
            "saved_path": saved_path,
            "verification": verification,
            "fixture": fixture,
        }))
        .unwrap_or_default();
        self.open_side_inspector_artifact(
            format!("fixture-{}", workflow.id),
            format!("{} · Replay Fixture", workflow.title),
            "replay_fixture".to_string(),
            payload,
            cx,
        );
    }

    fn save_workflow_as_template_action(
        &mut self,
        session_id: &str,
        workflow_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(workflow) = self
            .task_states
            .get(session_id)
            .and_then(|s| s.workflows.iter().find(|w| w.id == workflow_id))
            .cloned()
        else {
            return;
        };
        let spec = cnx_runtime::workflow::snapshot_to_saved_workflow(&workflow);
        let dir = self.active_workspace_dir().join(".codex").join("workflows");
        if let Ok(path) = cnx_runtime::workflow::save_workflow_spec_to_dir(&dir, &spec) {
            self.transcript_ui
                .expanded_tools
                .insert(SAVED_TEMPLATES_DISCLOSURE_KEY.to_string());
            self.status_message = if self.language == Language::Chinese {
                format!("已保存工作流模板至 {}", path.display())
            } else {
                format!("Saved workflow template to {}", path.display())
            };
            cx.notify();
        }
    }

    fn apply_saved_workflow_template_to_composer(
        &mut self,
        spec: SavedWorkflowSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delegate_payload = serde_json::to_string_pretty(&serde_json::json!({
            "title": spec.title,
            "mode": spec.mode,
            "review": spec.review_enabled,
            "tasks": spec.tasks,
        }))
        .unwrap_or_default();
        let prompt = if self.language == Language::Chinese {
            format!(
                "请按以下工作流模板 `{}` 调用 `delegate_agents` 并行执行（{}）：\n```json\n{delegate_payload}\n```",
                spec.title, spec.description
            )
        } else {
            format!(
                "Run saved workflow template `{}` ({}) via `delegate_agents`:\n```json\n{delegate_payload}\n```",
                spec.title, spec.description
            )
        };
        self.close_workflow_pane(window, cx);
        self.input_state.update(cx, |input, cx| {
            input.set_value(prompt.clone(), window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), prompt);
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(super) fn workflow_pane_view(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let Some(pane) = self.workflow_pane.as_ref() else {
            return div().into_any_element();
        };
        let workflow = self.task_states.get(&pane.session_id).and_then(|state| {
            state
                .workflows
                .iter()
                .find(|workflow| workflow.id == pane.workflow_id)
        });
        let focus = pane.focus.clone();
        let keyboard_scroll = pane.scroll.clone();
        let keyboard_landing = pane.landing.clone();
        let mut view = div()
            .id("workflow-run-pane")
            .relative()
            .track_focus(&pane.focus)
            .on_key_down(move |event, window, cx| {
                let stroke = &event.keystroke;
                if !focus.is_focused(window)
                    || stroke.modifiers.control
                    || stroke.modifiers.platform
                    || stroke.modifiers.alt
                {
                    return;
                }
                if let Some((top, _)) = crate::transcript_scroll::keyboard_target(
                    &stroke.key,
                    stroke.modifiers.shift,
                    -f32::from(keyboard_scroll.offset().y),
                    f32::from(keyboard_scroll.max_offset().y),
                    f32::from(keyboard_scroll.bounds().size.height),
                ) {
                    keyboard_landing.borrow_mut().cancel();
                    keyboard_scroll.set_offset(point(px(0.), px(-top)));
                    window.prevent_default();
                    window.refresh();
                    cx.stop_propagation();
                }
            })
            .v_flex()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(rgb(c.root_bg))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .flex_shrink_0()
                    .h(px(48.))
                    .px_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgba(c.card_border))
                    .child(Icon::new(Glyph::Workflow).size(px(16.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_medium()
                            .child(self.tr("工作流详情", "Workflow details")),
                    )
                    .child(
                        icon_button("close-workflow-pane", self.tr("关闭", "Close"), Glyph::X)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_workflow_pane(window, cx);
                            })),
                    ),
            );
        let Some(workflow) = workflow else {
            return view
                .child(
                    div()
                        .p_4()
                        .child(self.tr("此工作流已不可用", "This workflow is no longer available")),
                )
                .into_any_element();
        };
        let scope = WorkflowScope {
            session: &pane.session_id,
            workflow: &pane.workflow_id,
        };
        let stop_state = self.workflow_controls.stopping(&workflow.id);
        let workflow_id = workflow.id.clone();
        let amend_sid = pane.session_id.clone();
        let amend_wid = workflow.id.clone();
        let fixture_sid = pane.session_id.clone();
        let fixture_wid = workflow.id.clone();
        let save_tpl_sid = pane.session_id.clone();
        let save_tpl_wid = workflow.id.clone();
        let templates_open = self
            .transcript_ui
            .expanded_tools
            .contains(SAVED_TEMPLATES_DISCLOSURE_KEY);
        let measured_scroll = pane.scroll.clone();
        let measured_landing = pane.landing.clone();
        let wheel_landing = pane.landing.clone();
        let pointer_landing = pane.landing.clone();
        let stage_ids: Vec<_> = workflow
            .stages
            .iter()
            .map(|stage| stage.id.clone())
            .collect();
        let reduced_motion = self.preferences.reduced_motion;
        let entity_id = cx.entity_id();

        let typed_artifacts: Vec<WorkflowArtifact> = if !workflow.artifacts().is_empty() {
            workflow.artifacts().to_vec()
        } else {
            cnx_runtime::workflow::build_workflow_artifacts_for_snapshot(
                workflow,
                &workflow.delivery,
            )
        };

        view = view.child(
            div()
                .flex_shrink_0()
                .v_flex()
                .px_4()
                .py_3()
                .gap(px(6.))
                .border_b_1()
                .border_color(rgba(c.card_border))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .font_medium()
                                .child(workflow.title.clone()),
                        )
                        .when_some(workflow.resumed_from(), |row, prev_run| {
                            row.child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(rgba(c.card_user_bg))
                                    .text_size(px(10.5))
                                    .text_color(rgb(c.link))
                                    .child(format!(
                                        "↺ {} {prev_run}",
                                        self.tr("续跑自", "Resumed from")
                                    )),
                            )
                        })
                        .when(workflow.status == Status::Running, |row| {
                            row.child(
                                icon_button(
                                    "workflow-pane-stop",
                                    if stop_state == Some(true) {
                                        self.tr("正在停止…", "Stopping…")
                                    } else {
                                        self.tr("停止工作流", "Stop workflow")
                                    },
                                    Glyph::Square,
                                )
                                .disabled(stop_state != Some(false))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.stop_workflow(workflow_id.clone(), cx);
                                    },
                                )),
                            )
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .child(stage_marker(
                                    workflow.status,
                                    c,
                                    self.preferences.reduced_motion,
                                ))
                                .child(workflow_status_label(
                                    workflow.status,
                                    self.language == Language::Chinese,
                                ))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(format!(
                                            "· {} · {} {}",
                                            workflow.model,
                                            workflow.stages.len(),
                                            self.tr("个阶段", "stages")
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new("wf-pane-amend-resume")
                                        .secondary()
                                        .xsmall()
                                        .tooltip(self.tr(
                                            "复用已完成切片缓存（ImportedRunCache），修订未完成任务并续跑",
                                            "Reuse settled worker cache (ImportedRunCache) and amend remaining tasks",
                                        ))
                                        .child(self.tr("↺ 修订续跑", "↺ Amend & Resume"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.amend_and_resume_workflow_action(
                                                &amend_sid,
                                                &amend_wid,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("wf-pane-export-fixture")
                                        .ghost()
                                        .xsmall()
                                        .tooltip(self.tr(
                                            "导出确定性离线回放 Fixture 至 .codex/fixtures/ 并在侧栏校验检视",
                                            "Export deterministic replay fixture to .codex/fixtures/ and inspect",
                                        ))
                                        .child(self.tr("导出 Fixture", "Export Fixture"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.export_and_inspect_workflow_fixture_action(
                                                &fixture_sid,
                                                &fixture_wid,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("wf-pane-save-template")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("存为模板", "Save Template"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.save_workflow_as_template_action(
                                                &save_tpl_sid,
                                                &save_tpl_wid,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("wf-pane-toggle-templates")
                                        .ghost()
                                        .xsmall()
                                        .selected(templates_open)
                                        .child(self.tr("模板库", "Templates"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_tool_expansion(
                                                SAVED_TEMPLATES_DISCLOSURE_KEY,
                                            );
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .when(templates_open, |hdr| {
                    let ws = self.active_workspace_dir();
                    let templates = cnx_runtime::workflow::list_saved_workflows(Some(&ws));
                    hdr.child(
                        div()
                            .mt_1()
                            .p_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgba(c.card_user_bg))
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "已保存工作流模板 (Saved Workflows · .codex/workflows)",
                                        "Saved Workflow Templates (.codex/workflows)",
                                    )),
                            )
                            .children(templates.into_iter().take(6).enumerate().map(
                                |(tidx, spec)| {
                                    let title = spec.title.clone();
                                    let mode = spec.mode.clone();
                                    let task_cnt = spec.tasks.len();
                                    let spec_run = spec;
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_2()
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(rgb(c.card_bg))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(11.5))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .child(title),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(5.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgba(c.shortcut_bg))
                                                        .text_size(px(10.))
                                                        .font_family(
                                                            cx.theme().mono_font_family.clone(),
                                                        )
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(format!("{mode} · {task_cnt}")),
                                                ),
                                        )
                                        .child(
                                            Button::new(format!("wf-tpl-apply-{tidx}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("填入运行", "Load"))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.apply_saved_workflow_template_to_composer(
                                                            spec_run.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                },
                            )),
                    )
                }),
        );
        view.child(
            div()
                .id(scope.key(&["pane-phases"]))
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&pane.scroll)
                .on_scroll(move |event, _, _| {
                    wheel_landing
                        .borrow_mut()
                        .on_scroll(event.delta.pixel_delta(px(20.)));
                })
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    pointer_landing.borrow_mut().cancel();
                })
                .v_flex()
                .pt(px(10.))
                .pb_3()
                .children(workflow.stages.iter().enumerate().map(|(index, stage)| {
                    self.workflow_pane_stage(
                        scope,
                        workflow,
                        stage,
                        index + 1 < workflow.stages.len(),
                        c,
                        cx,
                    )
                }))
                .when(!typed_artifacts.is_empty(), |list| {
                    list.child(self.render_workflow_typed_artifacts_section(
                        scope,
                        &typed_artifacts,
                        c,
                        cx,
                    ))
                })
                .when(!workflow.delivery.trim().is_empty(), |list| {
                    list.child(
                        div()
                            .px_4()
                            .py_3()
                            .v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .font_medium()
                                    .child(self.tr("交付看板", "Deliverables")),
                            )
                            .child(gpui_kit::base::SelectableText::new(
                                scope.key(&["pane-delivery"]),
                                workflow.delivery.clone(),
                            )),
                    )
                }),
        )
        .child(
            // Paint follows the expanded list's layout, so child bounds are fresh.
            gpui::canvas(
                |_, _, _| (),
                move |_, _, window, cx| {
                    let mut landing = measured_landing.borrow_mut();
                    let Some(id) = landing.stage_id.as_ref() else {
                        return;
                    };
                    let Some(index) = stage_ids.iter().position(|stage| stage == id) else {
                        landing.cancel();
                        return;
                    };
                    let now = Instant::now();
                    let bounds = measured_scroll.bounds();
                    if bounds.size.height <= px(0.) {
                        return;
                    }
                    let target = measured_scroll
                        .bounds_for_item(index)
                        .map(|child| f32::from(child.top() - bounds.top()));
                    let offset = measured_scroll.offset();
                    if let Some(top) = landing.advance(
                        -f32::from(offset.y),
                        target,
                        f32::from(measured_scroll.max_offset().y),
                        reduced_motion,
                        now,
                    ) {
                        if offset.y != px(-top) {
                            measured_scroll.set_offset(point(offset.x, px(-top)));
                            cx.notify(entity_id);
                        }
                    }
                    if landing.stage_id.is_some() {
                        window.request_animation_frame();
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
    }

    fn render_workflow_typed_artifacts_section(
        &self,
        scope: WorkflowScope<'_>,
        artifacts: &[WorkflowArtifact],
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .px_4()
            .py_3()
            .v_flex()
            .gap(px(6.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_medium()
                            .child(self.tr("类型化交付产物", "Typed Artifacts")),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(format!(
                                "{} {}",
                                artifacts.len(),
                                self.tr("项可检视", "inspectable")
                            )),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .gap(px(5.))
                    .children(artifacts.iter().enumerate().map(|(aidx, art)| {
                        let badge = art.kind.badge_label();
                        let badge_fg = match art.kind {
                            WorkflowArtifactKind::File => rgb(c.link),
                            WorkflowArtifactKind::TestReport => rgb(c.accent_green),
                            WorkflowArtifactKind::ReplayFixture => rgb(c.workflow_active),
                            WorkflowArtifactKind::Metrics | WorkflowArtifactKind::Markdown => {
                                rgba(c.foreground_subtle)
                            }
                        };
                        let art_clone = art.clone();
                        div()
                            .id(scope.key(&["pane-artifact", &aidx.to_string()]))
                            .cursor_pointer()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgba(c.card_user_bg))
                            .hover(|s| s.bg(rgb(c.card_bg)))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if art_clone.kind == WorkflowArtifactKind::File {
                                    if let Some(ref rel_path) = art_clone.path {
                                        if art_clone
                                            .content
                                            .as_deref()
                                            .is_none_or(|txt| txt.lines().count() <= 1)
                                        {
                                            this.close_workflow_pane(window, cx);
                                            this.open_review_file(rel_path.clone(), window, cx);
                                            return;
                                        }
                                    }
                                }
                                let body = art_clone
                                    .content
                                    .clone()
                                    .unwrap_or_else(|| art_clone.summary.clone());
                                this.open_side_inspector_artifact(
                                    art_clone.id.clone(),
                                    art_clone.title.clone(),
                                    art_clone.kind.inspector_kind().to_string(),
                                    body,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgba(c.shortcut_bg))
                                                    .font_family(
                                                        cx.theme().mono_font_family.clone(),
                                                    )
                                                    .text_size(px(9.5))
                                                    .font_semibold()
                                                    .text_color(badge_fg)
                                                    .child(badge),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(12.5))
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(art.title.clone()),
                                            ),
                                    )
                                    .when(!art.summary.trim().is_empty(), |col| {
                                        col.child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(art.summary.clone()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(rgb(c.link))
                                    .child(self.tr("检视 ↗", "Inspect ↗")),
                            )
                    })),
            )
            .into_any_element()
    }

    fn workflow_pane_stage(
        &self,
        scope: WorkflowScope<'_>,
        workflow: &WorkflowSnapshot,
        stage: &Stage,
        has_next: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane = self
            .workflow_pane
            .as_ref()
            .expect("pane stage has an owner");
        let open = pane.phases.open.contains(&stage.id);
        let listed = pane.phases.listed.contains(&stage.id);
        let roster = stage_roster(&stage.nodes);
        let stage_id = stage.id.clone();
        let session_id = scope.session.to_owned();
        let workflow_id = scope.workflow.to_owned();
        let ring = cx.theme().ring;
        let stage_waiting_deps = if stage.status == Status::Waiting {
            let direct = workflow.waiting_dependencies_for(&stage.id);
            if !direct.is_empty() {
                direct
            } else {
                let mut agg = Vec::new();
                for n in stage.nodes.iter().filter(|n| n.status == Status::Waiting) {
                    for dep in workflow.waiting_dependencies_for(&n.id) {
                        if !agg.contains(&dep) {
                            agg.push(dep);
                        }
                    }
                }
                agg
            }
        } else {
            Vec::new()
        };

        div()
            .id(scope.key(&["pane-stage", &stage.id]))
            .relative()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .when(has_next, |section| {
                section.child(
                    div()
                        .absolute()
                        .left(px(19.))
                        .top(px(18.))
                        .bottom(px(0.))
                        .w(px(1.))
                        .bg(rgb(c.workflow_connector)),
                )
            })
            .child(
                gpui_kit::base::Button::new(scope.key(&["pane-phase", &stage.id]))
                    .relative()
                    .h(px(36.))
                    .w_full()
                    .pl(px(39.))
                    .pr_3()
                    .justify_start()
                    .aria_expanded(open)
                    .accessibility_label(format!(
                        "{} · {} · {}",
                        stage.label,
                        status_label(stage.status, self.language == Language::Chinese),
                        if open {
                            self.tr("收起阶段", "Collapse stage")
                        } else {
                            self.tr("展开阶段", "Expand stage")
                        }
                    ))
                    .hover(|style| style.bg(rgba(c.workflow_node_bg)))
                    .focus_visible(move |style| style.shadow(digest_focus_ring(ring)))
                    .child(
                        div()
                            .absolute()
                            .left(px(12.))
                            .top(px(10.))
                            .child(stage_marker(
                                stage.status,
                                c,
                                self.preferences.reduced_motion,
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_medium()
                                    .when(stage.status == Status::Waiting, |label| {
                                        label.font_normal().text_color(rgba(c.foreground_subtle))
                                    })
                                    .child(stage.label.clone()),
                            )
                            .when(!stage_waiting_deps.is_empty(), |row| {
                                let joined = stage_waiting_deps
                                    .iter()
                                    .take(2)
                                    .cloned()
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(10.5))
                                        .text_color(rgb(c.workflow_active))
                                        .child(crate::brand_icons::vector_micro_icon(
                                            crate::brand_icons::VectorMicroGlyph::Clock,
                                            10.,
                                            c.workflow_active,
                                        ))
                                        .child(format!(
                                            "{}: {joined}",
                                            self.tr("等待上游", "Waiting on")
                                        )),
                                )
                            })
                            .when(!open, |row| {
                                if roster.is_some() {
                                    row.child(roster_meter::RosterMeter {
                                        id: scope.key(&["pane-meter", &stage.id]).into(),
                                        counts: roster_meter::counts(stage),
                                        colors: *c,
                                        language: self.language,
                                        reduced_motion: self.preferences.reduced_motion,
                                    })
                                } else {
                                    row.child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(2.))
                                            .children(stage.nodes.iter().take(3).map(|node| {
                                                role_badge(node, c, self.preferences.reduced_motion)
                                            }))
                                            .when(stage.nodes.len() > 3, |cluster| {
                                                cluster.child(
                                                    div().text_size(px(10.)).child(format!(
                                                        "+{}",
                                                        stage.nodes.len() - 3
                                                    )),
                                                )
                                            }),
                                    )
                                }
                            })
                            .when_some(stage.visible_progress(), |row, progress| {
                                row.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgba(c.foreground_subtlest))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .child(format!(
                                            "{}/{}",
                                            progress.settled, progress.observed
                                        )),
                                )
                            })
                            .child(WorkflowChevron {
                                id: scope.key(&["pane-phase-chevron", &stage.id]).into(),
                                kind: ChevronKind::Phase,
                                expanded: open,
                                reduced_motion: self.preferences.reduced_motion,
                                color: rgba(c.foreground_subtlest),
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(pane) = this.workflow_pane.as_mut().filter(|pane| {
                            pane.session_id == session_id && pane.workflow_id == workflow_id
                        }) {
                            toggle(&mut pane.phases.open, &stage_id);
                        }
                        cx.notify();
                    })),
            )
            .when(open, |section| {
                let indexes = roster
                    .as_ref()
                    .map(|roster| roster.pinned.clone())
                    .unwrap_or_else(|| (0..stage.nodes.len()).collect());
                let mut body = div()
                    .pl(px(39.))
                    .pr_3()
                    .pt(px(2.))
                    .pb_3()
                    .v_flex()
                    .gap(px(6.))
                    .children(indexes.into_iter().map(|index| {
                        let node = &stage.nodes[index];
                        let node_deps = if node.status == Status::Waiting {
                            workflow.waiting_dependencies_for(&node.id)
                        } else {
                            Vec::new()
                        };
                        let node_el = self
                            .workflow_node(scope, stage, node, NodeSurface::Pane, c, cx)
                            .when(!node_deps.is_empty(), |col| {
                                col.child(
                                    div()
                                        .pl(px(10.))
                                        .text_size(px(10.5))
                                        .text_color(rgb(c.workflow_active))
                                        .child(format!(
                                            "↳ {}: {}",
                                            self.tr("等待上游", "Waiting on"),
                                            node_deps.join(", ")
                                        )),
                                )
                            });
                        WorkflowEntrance::arrive(
                            scope.key(&["pane-node-enter", &stage.id, &node.id]),
                            node_el,
                            Duration::ZERO,
                            self.preferences.reduced_motion,
                        )
                    }));
                if let Some(roster) = roster {
                    body = body.child(self.workflow_more_row(
                        scope,
                        stage,
                        &roster,
                        Some(listed),
                        Duration::ZERO,
                        c,
                        cx,
                    ));
                    if listed {
                        let mut roll = roll_frame();
                        let mut ordinal = 0;
                        for (group_index, (status, indexes)) in
                            groups(stage, &roster.rest).into_iter().enumerate()
                        {
                            roll = roll.child(
                                roll_heading_frame(group_index == 0)
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .child(tally_item(status, indexes.len(), c, self.language))
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(status_color(status, c))
                                            .child(status_label(
                                                status,
                                                self.language == Language::Chinese,
                                            )),
                                    )
                                    .child(
                                        div().ml(px(3.)).flex_1().h(px(1.)).bg(rgba(c.card_border)),
                                    ),
                            );
                            for index in indexes {
                                let node = &stage.nodes[index];
                                roll = roll.child(WorkflowEntrance::arrive(
                                    scope.key(&["pane-roll-enter", &stage.id, &node.id]),
                                    self.workflow_node(
                                        scope,
                                        stage,
                                        node,
                                        NodeSurface::Roll,
                                        c,
                                        cx,
                                    ),
                                    roll_delay(ordinal),
                                    self.preferences.reduced_motion,
                                ));
                                ordinal += 1;
                            }
                        }
                        body = body.child(WorkflowEntrance::unfold(
                            scope.key(&["pane-roll-unfold", &stage.id]),
                            roll,
                            self.preferences.reduced_motion,
                        ));
                    }
                }
                section.child(WorkflowEntrance::unfold(
                    scope.key(&["pane-stage-unfold", &stage.id]),
                    body,
                    self.preferences.reduced_motion,
                ))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        groups, roll_frame, roll_heading_frame, stage_roster, PhaseLanding, PhaseState, Stage,
        Status, LANDING_TRAVEL,
    };
    use cnx_runtime::workflow::{Node, NodeKind};
    use gpui_kit::{
        point, px, relative, AlignItems, Display, GridPlacement, GridTemplate, GridTemplateMinSize,
        Styled,
    };
    use std::time::{Duration, Instant};

    fn stage(id: &str, status: Status) -> Stage {
        Stage {
            id: id.into(),
            label: id.into(),
            status,
            nodes: vec![],
            progress: None,
        }
    }

    #[test]
    fn roster_roll_keeps_two_shrinkable_columns_and_reference_spacing() {
        let mut frame = roll_frame();
        let style = frame.style();
        assert_eq!(style.display, Some(Display::Grid));
        assert_eq!(
            style.grid_cols,
            Some(GridTemplate {
                repeat: 2,
                min_size: GridTemplateMinSize::Zero,
            })
        );
        assert_eq!(style.size.width, Some(relative(1.).into()));
        assert_eq!(style.min_size.width, Some(px(0.).into()));
        assert_eq!(style.gap.width, Some(px(8.).into()));
        assert_eq!(style.gap.height, None);
        assert_eq!(style.padding.top, Some(px(2.).into()));
    }

    #[test]
    fn roster_group_headings_span_both_columns_with_only_intergroup_margin() {
        for first in [true, false] {
            let mut heading = roll_heading_frame(first);
            let style = heading.style();
            assert_eq!(
                style.grid_location.as_ref().unwrap().column,
                GridPlacement::Span(2)..GridPlacement::Span(2)
            );
            assert_eq!(
                style.margin.top,
                Some(px(if first { 0. } else { 4. }).into())
            );
            assert_eq!(style.size.height, Some(px(22.).into()));
            assert_eq!(style.align_items, Some(AlignItems::Center));
            assert_eq!(style.gap.width, Some(px(5.).into()));
            assert_eq!(style.padding.left, Some(px(4.).into()));
        }
    }

    #[test]
    fn every_running_stage_opens_but_repeated_snapshots_preserve_manual_collapse() {
        let mut phases = PhaseState::default();
        let mut stages = vec![stage("a", Status::Running), stage("b", Status::Running)];
        phases.sync(&stages);
        assert_eq!(phases.open.len(), 2);
        phases.open.remove("a");
        phases.sync(&stages);
        assert!(!phases.open.contains("a"));
        stages[1].status = Status::Completed;
        phases.sync(&stages);
        assert!(phases.open.contains("a"));
        assert!(phases.open.contains("b"));
    }

    #[test]
    fn landing_opens_the_stage_and_roster_each_time_and_rejects_missing_targets() {
        let mut phases = PhaseState::default();
        let stages = vec![stage("a", Status::Completed), stage("b", Status::Failed)];
        assert_eq!(phases.land(&stages, "b"), Some(1));
        assert!(phases.open.contains("b"));
        assert!(phases.listed.contains("b"));
        phases.toggle_listed("b");
        assert!(!phases.listed.contains("b"));
        assert_eq!(phases.land(&stages, "b"), Some(1));
        assert!(phases.listed.contains("b"));
        assert_eq!(phases.land(&stages, "missing"), None);
        assert!(!phases.open.contains("missing"));
        phases.sync(&stages[..1]);
        assert!(!phases.open.contains("b"));
        assert!(!phases.listed.contains("b"));
    }

    #[test]
    fn landing_waits_for_layout_then_finishes_once_without_following_later_updates() {
        let now = Instant::now();
        let mut landing = PhaseLanding::default();
        landing.request("b");
        assert_eq!(landing.advance(40., None, 600., false, now), None);
        assert!(landing.motion.is_none());
        assert_eq!(
            landing.advance(40., Some(400.), 600., false, now),
            Some(40.)
        );
        let halfway = landing
            .advance(40., None, 600., false, now + LANDING_TRAVEL / 2)
            .unwrap();
        assert!(halfway > 40. && halfway < 400.);
        assert_eq!(
            landing.advance(halfway, None, 600., false, now + LANDING_TRAVEL),
            Some(400.)
        );
        assert!(landing.stage_id.is_none());
        assert!(landing.motion.is_none());
        assert_eq!(
            landing.advance(120., Some(450.), 600., false, now + LANDING_TRAVEL),
            None
        );
    }

    #[test]
    fn repeated_landings_replace_motion_from_the_current_position() {
        let now = Instant::now();
        let mut landing = PhaseLanding::default();
        landing.request("b");
        landing.advance(0., Some(400.), 600., false, now);
        let current = landing
            .advance(0., None, 600., false, now + Duration::from_millis(100))
            .unwrap();
        for id in ["b", "a"] {
            landing.request(id);
            assert_eq!(landing.stage_id.as_deref(), Some(id));
            assert_eq!(
                landing.advance(current, Some(100.), 600., false, now),
                Some(current)
            );
            assert_eq!(
                landing.advance(current, None, 600., false, now + LANDING_TRAVEL),
                Some(100.)
            );
        }
    }

    #[test]
    fn landing_cancellation_clears_pending_and_in_flight_requests() {
        let now = Instant::now();
        for started in [false, true] {
            let mut landing = PhaseLanding::default();
            landing.request("b");
            if started {
                landing.advance(0., Some(400.), 600., false, now);
            }
            landing.cancel();
            assert!(landing.stage_id.is_none());
            assert!(landing.motion.is_none());
            assert_eq!(landing.advance(30., Some(400.), 600., false, now), None);
        }
    }

    #[test]
    fn either_scroll_axis_cancels_landing_but_zero_delta_preserves_it() {
        let now = Instant::now();
        for started in [false, true] {
            for (x, y) in [(12., 0.), (0., -12.), (-12., 12.)] {
                let mut landing = PhaseLanding::default();
                landing.request("b");
                if started {
                    landing.advance(0., Some(400.), 600., false, now);
                }
                landing.on_scroll(point(px(0.), px(0.)));
                assert_eq!(landing.stage_id.as_deref(), Some("b"));
                assert_eq!(landing.motion.is_some(), started);
                landing.on_scroll(point(px(x), px(y)));
                assert!(landing.stage_id.is_none());
                assert!(landing.motion.is_none());
                assert_eq!(landing.advance(30., Some(400.), 600., false, now), None);
            }
        }
    }

    #[test]
    fn reduced_motion_lands_immediately_and_can_settle_an_existing_transition() {
        let now = Instant::now();
        for started in [false, true] {
            let mut landing = PhaseLanding::default();
            landing.request("b");
            if started {
                landing.advance(0., Some(400.), 600., false, now);
            }
            assert_eq!(landing.advance(0., Some(400.), 600., true, now), Some(400.));
            assert!(landing.stage_id.is_none());
            assert!(landing.motion.is_none());
        }
    }

    #[test]
    fn landing_clamps_every_frame_to_resized_bounds_and_handles_non_scrollable_lists() {
        let now = Instant::now();
        let mut landing = PhaseLanding::default();
        landing.request("b");
        landing.advance(0., Some(900.), 600., false, now);
        assert_eq!(
            landing.advance(0., None, 80., false, now + LANDING_TRAVEL / 2),
            Some(80.)
        );
        assert_eq!(
            landing.advance(80., None, 80., false, now + LANDING_TRAVEL),
            Some(80.)
        );
        landing.request("a");
        assert_eq!(landing.advance(0., Some(40.), 0., false, now), Some(0.));
        assert!(landing.stage_id.is_none());
    }

    #[test]
    fn stage_removal_cancels_pending_or_moving_landings_but_snapshot_refresh_does_not() {
        let now = Instant::now();
        let stages = vec![stage("a", Status::Running), stage("b", Status::Completed)];
        for started in [false, true] {
            let mut landing = PhaseLanding::default();
            landing.request("b");
            if started {
                landing.advance(0., Some(400.), 600., false, now);
            }
            landing.sync(&stages);
            assert_eq!(landing.stage_id.as_deref(), Some("b"));
            landing.sync(&stages[..1]);
            assert!(landing.stage_id.is_none());
            assert!(landing.motion.is_none());
        }
    }

    #[test]
    fn grouped_rest_preserves_each_node_once_and_does_not_disguise_interruptions() {
        let mut stage = stage("roster", Status::Failed);
        for (i, status) in [
            Status::Completed,
            Status::Failed,
            Status::Running,
            Status::Waiting,
            Status::Interrupted,
            Status::Failed,
            Status::Completed,
            Status::Completed,
            Status::Completed,
        ]
        .into_iter()
        .enumerate()
        {
            stage.nodes.push(Node {
                id: i.to_string(),
                label: i.to_string(),
                kind: NodeKind::Agent,
                avatar_index: None,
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
        let roster = stage_roster(&stage.nodes).unwrap();
        let groups = groups(&stage, &roster.rest);
        assert_eq!(
            groups.iter().map(|(status, _)| *status).collect::<Vec<_>>(),
            vec![Status::Interrupted, Status::Completed]
        );
        let mut all = roster.pinned.clone();
        all.extend(
            groups
                .iter()
                .flat_map(|(_, indexes)| indexes.iter().copied()),
        );
        all.sort_unstable();
        assert_eq!(all, (0..stage.nodes.len()).collect::<Vec<_>>());
        assert_eq!(groups.last().unwrap().1, vec![6, 7, 8]);
    }

    #[test]
    fn groups_follow_attention_order_and_keep_source_order_within_each_status() {
        let mut stage = stage("groups", Status::Running);
        for (index, status) in [
            Status::Completed,
            Status::Failed,
            Status::Running,
            Status::Waiting,
            Status::Interrupted,
            Status::Failed,
            Status::Completed,
        ]
        .into_iter()
        .enumerate()
        {
            stage.nodes.push(Node {
                id: index.to_string(),
                label: index.to_string(),
                kind: NodeKind::Agent,
                avatar_index: None,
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
        assert_eq!(
            groups(&stage, &(0..7).collect::<Vec<_>>()),
            vec![
                (Status::Failed, vec![1, 5]),
                (Status::Running, vec![2]),
                (Status::Waiting, vec![3]),
                (Status::Interrupted, vec![4]),
                (Status::Completed, vec![0, 6]),
            ]
        );
        assert!(groups(&stage, &[]).is_empty());
    }
}
