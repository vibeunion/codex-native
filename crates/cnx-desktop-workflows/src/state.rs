//! Typed `StateSlot` structs and host-decoupled dispatchers for desktop automations,
//! skills, and custom prompt templates.

use cnx_app::desktop_state;
use cnx_desktop_kernel::{
    StateSlot, WorkflowsHost, DOMAIN_COMPOSER, DOMAIN_SETTINGS, DOMAIN_SIDEBAR, DOMAIN_TRANSCRIPT,
};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::gpui::{Entity, Task};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub struct AutomationState {
    pub automation_inbox: Vec<desktop_state::AutomationInboxItem>,
    pub automations_tab: usize,
    pub automation_schedule_kind: desktop_state::AutomationScheduleKind,
    pub automation_use_worktree: bool,
    pub automation_gh_notice: String,
    pub automation_runs: Vec<desktop_state::AutomationRunRecord>,
    pub automation_run_starts: HashMap<String, u64>,
    pub automation_trigger_kind: desktop_state::AutomationTriggerKind,
    pub automation_reuse_thread: bool,
    pub automation_watch_fingerprint: u64,
    pub automation_git_head: String,
    pub automations: Vec<desktop_state::Automation>,
    pub automation_form: bool,
    pub automation_editing: Option<String>,
    pub automation_form_workspace: Option<String>,
    pub automation_form_model: Option<String>,
    pub automation_form_effort: Option<String>,
    pub automation_error: String,
    pub inbox_apply_confirm: Option<String>,
    pub timer: Option<Task<()>>,
    pub inputs: Option<AutomationInputs>,
}

pub struct AutomationInputs {
    pub automation_cron_input: Entity<InputState>,
    pub automation_trigger_filter_input: Entity<InputState>,
    pub automation_name: Entity<InputState>,
    pub automation_prompt: Entity<TextareaState>,
    pub automation_minutes: Entity<InputState>,
}

pub struct SkillPromptInputs {
    pub skill_slug_input: Entity<InputState>,
    pub skill_name_input: Entity<InputState>,
    pub skill_name_en_input: Entity<InputState>,
    pub skill_desc_input: Entity<InputState>,
    pub skill_desc_en_input: Entity<InputState>,
    pub skill_body_input: Entity<TextareaState>,
    pub skill_github_input: Entity<InputState>,
    pub skill_record_name_input: Entity<InputState>,
    pub skill_record_desc_input: Entity<InputState>,
    pub github_skill_repo_input: Entity<InputState>,
    pub skill_eval_input: Entity<TextareaState>,
    pub skill_search_input: Entity<InputState>,
    pub prompt_name_input: Entity<InputState>,
    pub prompt_desc_input: Entity<InputState>,
    pub prompt_body_input: Entity<TextareaState>,
    pub prompt_new_name_input: Entity<InputState>,
    pub prompt_new_desc_input: Entity<InputState>,
    pub prompt_history_query_input: Entity<InputState>,
}

pub struct SkillPromptState {
    pub skills_tab: u8,
    pub skill_add_drawer_open: bool,
    pub disabled_skills: HashSet<String>,
    pub skill_editor_open: bool,
    pub skill_editing_path: Option<PathBuf>,
    pub skill_status_notice: String,
    pub skill_translate_busy: bool,
    pub skill_translate_task: Option<Task<()>>,
    pub skill_record_open: bool,
    pub skill_record_notice: String,
    pub github_skill_results: Vec<cnx_runtime::GitHubSkillEntry>,
    pub github_skill_busy: bool,
    pub github_skill_notice: String,
    pub skill_eval_target_id: String,
    pub skill_eval_report: Option<cnx_runtime::SkillEvalReport>,
    pub custom_prompts: Vec<cnx_runtime::CustomPromptTemplate>,
    pub prompt_library_open: bool,
    pub prompt_selected_idx: Option<usize>,
    pub prompt_var_inputs: Vec<(String, Entity<InputState>)>,
    pub prompt_notice: String,
    pub prompt_history_cursor: Option<usize>,
    pub prompt_history_stashed_draft: String,
    pub prompt_history_search_open: bool,
    pub inputs: Option<SkillPromptInputs>,
}

impl StateSlot for AutomationState {
    const DOMAIN_MASK: u8 = DOMAIN_SIDEBAR | DOMAIN_SETTINGS;
}

impl StateSlot for SkillPromptState {
    const DOMAIN_MASK: u8 = DOMAIN_COMPOSER | DOMAIN_TRANSCRIPT;
}

/// Switches the active tab in the automations pane and notifies the owning domains.
pub fn dispatch_select_automations_tab(
    automations_tab: &mut usize,
    next_tab: usize,
    host: &mut dyn WorkflowsHost,
) -> bool {
    if *automations_tab == next_tab {
        return false;
    }
    *automations_tab = next_tab;
    host.bump_epochs(AutomationState::DOMAIN_MASK);
    true
}

/// Switches the active tab in the skills panel and notifies the owning domains.
pub fn dispatch_set_skills_tab(
    skills_tab: &mut u8,
    next_tab: u8,
    host: &mut dyn WorkflowsHost,
) -> bool {
    if *skills_tab == next_tab {
        return false;
    }
    *skills_tab = next_tab;
    host.bump_epochs(SkillPromptState::DOMAIN_MASK);
    true
}

/// Enables or disables a skill identifier, persists the active session, and invalidates
/// composer/transcript domains. Returns `true` when the skill is now enabled.
pub fn dispatch_toggle_skill_disabled(
    disabled_skills: &mut HashSet<String>,
    skill_id: &str,
    host: &mut dyn WorkflowsHost,
) -> bool {
    let trimmed = skill_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    let now_enabled = if disabled_skills.contains(trimmed) {
        disabled_skills.remove(trimmed);
        true
    } else {
        disabled_skills.insert(trimmed.to_string());
        false
    };
    host.persist_active_session();
    host.bump_epochs(SkillPromptState::DOMAIN_MASK);
    now_enabled
}

/// Stages a rendered custom prompt template into the composer via the narrow host contract.
pub fn dispatch_stage_prompt_template(
    prompt_library_open: &mut bool,
    rendered_text: String,
    host: &mut dyn WorkflowsHost,
) -> bool {
    let trimmed = rendered_text.trim();
    if trimmed.is_empty() {
        return false;
    }
    *prompt_library_open = false;
    host.stage_workflow_prompt(trimmed.to_string());
    host.bump_epochs(DOMAIN_COMPOSER);
    true
}

#[cfg(test)]
mod tests {
    use super::{
        dispatch_select_automations_tab, dispatch_set_skills_tab, dispatch_stage_prompt_template,
        dispatch_toggle_skill_disabled, AutomationState, SkillPromptState,
    };
    use cnx_desktop_kernel::{
        DesktopHost, HostEffectSink, KernelEffect, ShellSnapshot, StateSlot, WorkflowsHost,
        DOMAIN_COMPOSER, DOMAIN_SETTINGS, DOMAIN_SIDEBAR, DOMAIN_TRANSCRIPT,
    };
    use std::collections::HashSet;

    struct RecordingWorkflowsHost {
        snap: ShellSnapshot,
        effects: Vec<KernelEffect>,
    }

    impl HostEffectSink for RecordingWorkflowsHost {
        fn emit(&mut self, effect: KernelEffect) {
            self.effects.push(effect);
        }
    }

    impl DesktopHost for RecordingWorkflowsHost {
        fn shell(&self) -> &ShellSnapshot {
            &self.snap
        }
    }

    impl WorkflowsHost for RecordingWorkflowsHost {}

    #[test]
    fn slot_domain_masks_match_expected_boundaries() {
        assert_eq!(
            AutomationState::DOMAIN_MASK,
            DOMAIN_SIDEBAR | DOMAIN_SETTINGS
        );
        assert_eq!(
            SkillPromptState::DOMAIN_MASK,
            DOMAIN_COMPOSER | DOMAIN_TRANSCRIPT
        );
    }

    #[test]
    fn dispatchers_route_tabs_skill_toggles_and_prompt_staging_through_host() {
        let mut host = RecordingWorkflowsHost {
            snap: ShellSnapshot::default(),
            effects: Vec::new(),
        };

        let mut auto_tab = 0usize;
        assert!(!dispatch_select_automations_tab(
            &mut auto_tab,
            0,
            &mut host
        ));
        assert!(dispatch_select_automations_tab(&mut auto_tab, 2, &mut host));
        assert_eq!(auto_tab, 2);

        let mut skills_tab = 0u8;
        assert!(!dispatch_set_skills_tab(&mut skills_tab, 0, &mut host));
        assert!(dispatch_set_skills_tab(&mut skills_tab, 1, &mut host));
        assert_eq!(skills_tab, 1);

        let mut disabled = HashSet::new();
        assert!(!dispatch_toggle_skill_disabled(
            &mut disabled,
            "   ",
            &mut host
        ));
        assert!(!dispatch_toggle_skill_disabled(
            &mut disabled,
            "git-audit",
            &mut host
        ));
        assert!(disabled.contains("git-audit"));
        assert!(dispatch_toggle_skill_disabled(
            &mut disabled,
            "git-audit",
            &mut host
        ));
        assert!(!disabled.contains("git-audit"));

        let mut lib_open = true;
        assert!(!dispatch_stage_prompt_template(
            &mut lib_open,
            "  ".into(),
            &mut host
        ));
        assert!(lib_open);
        assert!(dispatch_stage_prompt_template(
            &mut lib_open,
            "Review this diff carefully.".into(),
            &mut host
        ));
        assert!(!lib_open);

        assert_eq!(
            host.effects,
            vec![
                KernelEffect::BumpEpochs(DOMAIN_SIDEBAR | DOMAIN_SETTINGS),
                KernelEffect::BumpEpochs(DOMAIN_COMPOSER | DOMAIN_TRANSCRIPT),
                KernelEffect::PersistActiveSession,
                KernelEffect::BumpEpochs(DOMAIN_COMPOSER | DOMAIN_TRANSCRIPT),
                KernelEffect::PersistActiveSession,
                KernelEffect::BumpEpochs(DOMAIN_COMPOSER | DOMAIN_TRANSCRIPT),
                KernelEffect::StageComposerDraft {
                    text: "Review this diff carefully.".into(),
                    focus_composer: true,
                },
                KernelEffect::BumpEpochs(DOMAIN_COMPOSER),
            ]
        );
    }
}
