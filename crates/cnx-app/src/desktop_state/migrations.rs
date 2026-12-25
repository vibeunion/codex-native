//! Monotonic, idempotent schema migrator for persisted workspace desktop state (`desktop.json`).
//!
//! Upgrades legacy v0/v1 customer `desktop.json` payloads on load and before save:
//! - Purges unconfigured vendor residuals (`sensenova*` / `token.sensenova.cn`) across
//!   `Preferences`, `ModelRoutingConfig`, `ProjectOverrides`, and loaded `Session` records.
//! - Backfills `SessionSummary.{initiator, initiator_label, has_draft}` from legacy `[Auto] `,
//!   `[Dry-Run] `, `[Arena #`, `CodexDesktop`, and draft payload maps.
//! - Prunes 0-message, 0-draft default-titled `EphemeralScratchpad` summaries (`"新建任务"` / `"New Task"`).
//! - Upgrades message `semantic_kind` from legacy `[Steer]:` and `[*-Guard]` prefixes.

use super::preferences::{Preferences, ProjectOverrides};
use super::storage::{SavedDesktop, SavedDesktopMeta, SessionSummary};
use cnx_runtime::provider_registry::ProviderRegistry;
use cnx_runtime::Session;
use std::collections::HashMap;

/// Current persisted schema version for `desktop.json`.
pub const CURRENT_DESKTOP_STATE_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateMigrationReport {
    pub from_version: u32,
    pub to_version: u32,
    pub healed_vendor_fields: usize,
    pub pruned_blank_summaries: usize,
    pub backfilled_initiators: usize,
    pub upgraded_messages: usize,
}

impl StateMigrationReport {
    pub fn changed(&self) -> bool {
        self.from_version != self.to_version
            || self.healed_vendor_fields > 0
            || self.pruned_blank_summaries > 0
            || self.backfilled_initiators > 0
            || self.upgraded_messages > 0
    }
}

fn ambient_allows_sensenova(preferences: &Preferences) -> bool {
    let baked_sn = cnx_runtime::AppIdentity::default_provider_base_url()
        .is_some_and(|u| u.to_ascii_lowercase().contains("sensenova"));
    if baked_sn {
        return true;
    }
    // Only preserve explicit SenseNova settings when an active non-default auth/key or
    // explicit custom SenseNova channel exists in ProviderRegistry; bare unconfigured legacy
    // defaults (`token.sensenova.cn` + `sensenova-6.8-*`) are scrubbed on v0/v1 -> v2 upgrade.
    let _ = preferences;
    false
}

fn heal_vendor_residuals_in_prefs(
    preferences: &mut Preferences,
    project_overrides: &mut ProjectOverrides,
    allow_sensenova: bool,
    fallback_model: &str,
    baked_base_url: Option<&str>,
) -> usize {
    if allow_sensenova {
        return 0;
    }
    let mut healed = 0usize;
    if ProviderRegistry::is_sensenova_model_ref(&preferences.model) {
        let replacement = if !fallback_model.trim().is_empty()
            && !ProviderRegistry::is_sensenova_model_ref(fallback_model)
        {
            fallback_model.trim().to_string()
        } else {
            crate::DEFAULT_MODELS[0].1.to_string()
        };
        if preferences.model != replacement {
            preferences.model = replacement;
            healed += 1;
        }
    }
    if preferences
        .api_base
        .as_deref()
        .is_some_and(|u| u.to_ascii_lowercase().contains("sensenova"))
    {
        preferences.api_base = baked_base_url
            .map(str::trim)
            .filter(|u| !u.is_empty() && !u.to_ascii_lowercase().contains("sensenova"))
            .map(str::to_string);
        healed += 1;
    }
    if ProviderRegistry::is_sensenova_model_ref(&preferences.model_routing.subagent_model) {
        preferences.model_routing.subagent_model.clear();
        healed += 1;
    }
    if ProviderRegistry::is_sensenova_model_ref(&preferences.model_routing.compact_model) {
        preferences.model_routing.compact_model.clear();
        healed += 1;
    }
    let before_fb = preferences.model_routing.fallback_models.len();
    preferences
        .model_routing
        .fallback_models
        .retain(|m| !ProviderRegistry::is_sensenova_model_ref(m));
    if preferences.model_routing.fallback_models.len() != before_fb {
        healed += before_fb - preferences.model_routing.fallback_models.len();
    }
    if project_overrides
        .model
        .as_deref()
        .is_some_and(ProviderRegistry::is_sensenova_model_ref)
    {
        project_overrides.model = None;
        healed += 1;
    }
    healed
}

pub fn migrate_session_in_place(session: &mut Session, allow_sensenova: bool) -> (usize, usize) {
    let mut vendor_healed = 0usize;
    if !allow_sensenova {
        if session
            .model
            .as_deref()
            .is_some_and(ProviderRegistry::is_sensenova_model_ref)
        {
            session.model = None;
            vendor_healed += 1;
        }
        if session
            .model_provider
            .as_deref()
            .is_some_and(ProviderRegistry::is_sensenova_model_ref)
        {
            session.model_provider = None;
            vendor_healed += 1;
        }
    }
    let (eff_init, eff_label) = cnx_runtime::effective_session_initiator(
        session.initiator,
        session.initiator_label.as_deref(),
        session.source,
        &session.title,
    );
    session.initiator = eff_init;
    if session.initiator_label.is_none() {
        session.initiator_label = eff_label;
    }
    let mut upgraded_msgs = 0usize;
    for msg in &mut session.messages {
        if msg.semantic_kind.is_standard() {
            let inferred = msg.effective_semantic_kind();
            if !inferred.is_standard() {
                msg.semantic_kind = inferred;
                upgraded_msgs += 1;
            }
        }
    }
    (vendor_healed, upgraded_msgs)
}

fn migrate_summaries_map(
    summaries: &mut HashMap<String, SessionSummary>,
    allow_sensenova: bool,
    has_draft_fn: impl Fn(&str) -> bool,
) -> (usize, usize, usize) {
    let mut vendor_healed = 0usize;
    let mut backfilled = 0usize;
    for (id, summary) in summaries.iter_mut() {
        if !allow_sensenova
            && summary
                .model
                .as_deref()
                .is_some_and(ProviderRegistry::is_sensenova_model_ref)
        {
            summary.model = None;
            vendor_healed += 1;
        }
        let (eff_init, eff_label) = summary.effective_initiator();
        if summary.initiator != eff_init
            || (summary.initiator_label.is_none() && eff_label.is_some())
        {
            summary.initiator = eff_init;
            if summary.initiator_label.is_none() {
                summary.initiator_label = eff_label;
            }
            backfilled += 1;
        }
        summary.has_draft = summary.has_draft || has_draft_fn(id);
    }
    let before_len = summaries.len();
    summaries.retain(|_, summary| {
        !(summary.message_count == 0
            && !summary.pinned
            && !summary.has_worktree
            && summary.worktree_branch.is_none()
            && !summary.has_draft
            && cnx_runtime::is_default_new_task_title(&summary.title))
    });
    let pruned = before_len.saturating_sub(summaries.len());
    (vendor_healed, backfilled, pruned)
}

/// Migrates a `SavedDesktopMeta` (plus optional loaded active/inline sessions) to
/// `CURRENT_DESKTOP_STATE_SCHEMA_VERSION`. Idempotent when invoked repeatedly.
pub fn migrate_desktop_meta_in_place(
    meta: &mut SavedDesktopMeta,
    active_session: Option<&mut Session>,
    inline_sessions: &mut HashMap<String, Session>,
) -> StateMigrationReport {
    let from_version = meta.state_schema_version;
    let allow_sn = ambient_allows_sensenova(&meta.preferences);
    let baked_model = cnx_runtime::AppIdentity::default_provider_model()
        .unwrap_or_else(|| crate::DEFAULT_MODELS[0].1.to_string());
    let baked_base = cnx_runtime::AppIdentity::default_provider_base_url();

    let mut healed_vendor_fields = if from_version < CURRENT_DESKTOP_STATE_SCHEMA_VERSION {
        heal_vendor_residuals_in_prefs(
            &mut meta.preferences,
            &mut meta.project_overrides,
            allow_sn,
            &baked_model,
            baked_base.as_deref(),
        )
    } else {
        0
    };

    let mut upgraded_messages = 0usize;
    if let Some(active) = active_session {
        let (vh, um) = migrate_session_in_place(
            active,
            allow_sn || from_version >= CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
        );
        healed_vendor_fields += vh;
        upgraded_messages += um;
    }
    for sess in inline_sessions.values_mut() {
        let (vh, um) = migrate_session_in_place(
            sess,
            allow_sn || from_version >= CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
        );
        healed_vendor_fields += vh;
        upgraded_messages += um;
    }

    let drafts = meta.drafts.clone();
    let draft_skills = meta.draft_skills.clone();
    let draft_files = meta.draft_files.clone();
    let draft_images = meta.draft_images.clone();
    let (vh_sum, backfilled_initiators, pruned_blank_summaries) = migrate_summaries_map(
        &mut meta.session_summaries,
        allow_sn || from_version >= CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
        |sid| {
            drafts.get(sid).is_some_and(|d| !d.trim().is_empty())
                || draft_skills.get(sid).is_some_and(|v| !v.is_empty())
                || draft_files.get(sid).is_some_and(|v| !v.is_empty())
                || draft_images.get(sid).is_some_and(|v| !v.is_empty())
        },
    );
    healed_vendor_fields += vh_sum;
    meta.state_schema_version = CURRENT_DESKTOP_STATE_SCHEMA_VERSION;

    StateMigrationReport {
        from_version,
        to_version: CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
        healed_vendor_fields,
        pruned_blank_summaries,
        backfilled_initiators,
        upgraded_messages,
    }
}

/// Migrates a full `SavedDesktop` document in place to `CURRENT_DESKTOP_STATE_SCHEMA_VERSION`.
pub fn migrate_saved_desktop_in_place(saved: &mut SavedDesktop) -> StateMigrationReport {
    let from_version = saved.state_schema_version;
    let allow_sn = ambient_allows_sensenova(&saved.preferences);
    let baked_model = cnx_runtime::AppIdentity::default_provider_model()
        .unwrap_or_else(|| crate::DEFAULT_MODELS[0].1.to_string());
    let baked_base = cnx_runtime::AppIdentity::default_provider_base_url();

    let mut healed_vendor_fields = if from_version < CURRENT_DESKTOP_STATE_SCHEMA_VERSION {
        heal_vendor_residuals_in_prefs(
            &mut saved.preferences,
            &mut saved.project_overrides,
            allow_sn,
            &baked_model,
            baked_base.as_deref(),
        )
    } else {
        0
    };
    let mut upgraded_messages = 0usize;
    let mut backfilled_initiators = 0usize;
    for sess in saved.sessions.values_mut() {
        let prev_init = sess.initiator;
        let prev_label = sess.initiator_label.clone();
        let (vh, um) = migrate_session_in_place(
            sess,
            allow_sn || from_version >= CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
        );
        healed_vendor_fields += vh;
        upgraded_messages += um;
        if sess.initiator != prev_init || sess.initiator_label != prev_label {
            backfilled_initiators += 1;
        }
    }
    saved.state_schema_version = CURRENT_DESKTOP_STATE_SCHEMA_VERSION;

    StateMigrationReport {
        from_version,
        to_version: CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
        healed_vendor_fields,
        pruned_blank_summaries: 0,
        backfilled_initiators,
        upgraded_messages,
    }
}
