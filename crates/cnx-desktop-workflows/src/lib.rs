//! Pure-GPUI desktop automations, skills, and custom prompt template sub-crate.

pub mod state;

pub use state::{
    dispatch_select_automations_tab, dispatch_set_skills_tab, dispatch_stage_prompt_template,
    dispatch_toggle_skill_disabled, AutomationInputs, AutomationState, SkillPromptInputs,
    SkillPromptState,
};
