//! Typed `DOMAIN_REVIEW` state slots (`GitHubInputs`, `GitHubState`, `GitToolsState`,
//! `ReviewUiState`) and `ReviewHost`-decoupled action dispatchers.

use cnx_app::github::{self, CodeReviewHost, PrInboxSection};
use cnx_app::review;
use cnx_desktop_kernel::{
    ReviewHost, StateSlot, DOMAIN_COMPOSER, DOMAIN_REVIEW,
};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::gpui::{Entity, FocusHandle, ScrollHandle};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub struct GitHubInputs {
    pub pr_reply_input: Entity<InputState>,
    pub gh_review_body_input: Entity<InputState>,
    pub gh_new_issue_title_input: Entity<InputState>,
    pub gh_new_issue_body_input: Entity<InputState>,
    pub gh_new_issue_labels_input: Entity<InputState>,
    pub gh_issue_reply_input: Entity<InputState>,
    pub gh_release_tag_input: Entity<InputState>,
    pub gh_release_title_input: Entity<InputState>,
    pub gh_release_notes_input: Entity<InputState>,
    pub gh_wf_inputs_input: Entity<InputState>,
    pub pr_title_input: Entity<InputState>,
    pub pr_body_input: Entity<TextareaState>,
    pub pr_base_input: Entity<InputState>,
    pub gh_pr_labels_input: Entity<InputState>,
    pub gh_pr_reviewers_input: Entity<InputState>,
    pub gh_filter_input: Entity<InputState>,
    pub gh_issue_labels_input: Entity<InputState>,
    pub gh_issue_assignees_input: Entity<InputState>,
}

pub struct GitHubState {
    pub gh_prs: Vec<github::GhPrSummary>,
    pub gh_issues: Vec<github::GhIssueSummary>,
    pub gh_loading: bool,
    pub gh_error: String,
    pub gh_selected_pr_comments: Vec<(u64, Vec<github::GhPrReviewComment>)>,
    pub pr_reply_target: Option<(u64, u64)>,
    pub gh_workflow_runs: Vec<github::GhWorkflowRun>,
    pub gh_actions_notice: String,
    pub gh_review_event: github::PrReviewEvent,
    pub gh_pr_annotations: HashMap<u64, Vec<github::GhCheckAnnotation>>,
    pub gh_issue_comments_open: Option<u64>,
    pub gh_issue_comments: HashMap<u64, Vec<github::GhIssueComment>>,
    pub gh_releases: Vec<github::GhReleaseSummary>,
    pub gh_release_draft: bool,
    pub gh_local_workflows: Vec<github::LocalWorkflowSpec>,
    pub pr_create_open: bool,
    pub pr_draft_mode: bool,
    pub pr_include_template: bool,
    pub pr_merge_strategy: github::PrMergeStrategy,
    pub active_pr_diff_number: Option<u64>,
    pub active_pr_diff_files: Vec<(String, String)>,
    pub active_pr_diff_selected: Option<String>,
    pub active_pr_diff_revision: Option<String>,
    pub gh_pr_meta_target: Option<u64>,
    pub gh_security_open: bool,
    pub gh_security_alerts: Vec<github::GhSecurityAlert>,
    pub gh_security_notice: String,
    pub gh_inbox_open: bool,
    pub gh_review_requested_prs: Vec<github::GhPrSummary>,
    pub gh_notifications: Vec<github::GhNotificationItem>,
    pub gh_inbox_notice: String,
    pub gh_wf_jobs_target: Option<u64>,
    pub gh_wf_jobs: Vec<github::GhWorkflowJob>,
    pub gh_issue_meta_target: Option<u64>,
    pub inputs: Option<GitHubInputs>,
    pub gh_wf_artifacts_target: Option<u64>,
    pub gh_wf_artifacts: Vec<github::GhWorkflowArtifact>,
    pub gh_wf_artifacts_busy: bool,
    pub gh_ci_env_open: bool,
    pub gh_ci_env_busy: bool,
    pub gh_repo_variables: Vec<github::GhRepoVariable>,
    pub gh_repo_secrets: Vec<github::GhRepoSecretMeta>,
    pub gh_repo_environments: Vec<github::GhRepoEnvironment>,
    pub gh_var_name_input: Option<Entity<InputState>>,
    pub gh_var_value_input: Option<Entity<InputState>>,
    pub gh_issue_templates: Vec<github::GhIssueTemplate>,
    pub gh_gists_open: bool,
    pub gh_gists_busy: bool,
    pub gh_gists: Vec<github::GhGistSummary>,
    pub gh_gist_preview: Option<(String, String)>,
    pub gh_gist_confirm_delete: Option<String>,
    pub gh_pr_commits_target: Option<u64>,
    pub gh_pr_commits: Vec<github::GhPrCommitItem>,
    pub gh_branch_protection: Option<github::GhBranchProtectionSummary>,
    pub gh_branch_protection_notice: String,
    pub gh_milestones_open: bool,
    pub gh_milestones_busy: bool,
    pub gh_milestones: Vec<github::GhMilestoneSummary>,
    pub gh_milestone_title_input: Option<Entity<InputState>>,
    pub gh_milestone_due_input: Option<Entity<InputState>>,
    pub gh_workflow_audit_open: bool,
    pub gh_workflow_audit_findings: Vec<github::WorkflowAuditFinding>,
    pub gh_labels_open: bool,
    pub gh_labels_busy: bool,
    pub gh_labels: Vec<github::GhRepoLabel>,
    pub gh_label_name_input: Option<Entity<InputState>>,
    pub gh_label_color_input: Option<Entity<InputState>>,
    pub gh_label_desc_input: Option<Entity<InputState>>,
    pub gh_label_confirm_delete: Option<String>,
    pub gh_discussions_open: bool,
    pub gh_discussions_busy: bool,
    pub gh_discussions: Vec<github::GhDiscussionSummary>,
    pub gh_discussion_selected: Option<u64>,
    pub gh_discussion_reply_input: Option<Entity<InputState>>,
    pub gh_discussions_notice: String,
    pub gh_search_open: bool,
    pub gh_search_busy: bool,
    pub gh_search_kind: github::GhSearchKind,
    pub gh_search_repo_only: bool,
    pub gh_search_input: Option<Entity<InputState>>,
    pub gh_search_hits: Vec<github::GhSearchHit>,
    pub gh_caches_open: bool,
    pub gh_caches_busy: bool,
    pub gh_caches: Vec<github::GhActionsCacheItem>,
    pub gh_cache_confirm_delete: Option<u64>,
    pub gh_release_assets_tag: Option<String>,
    pub gh_release_assets_busy: bool,
    pub gh_release_assets: Vec<github::GhReleaseAsset>,
    pub gh_release_upload_path_input: Option<Entity<InputState>>,
    pub gh_more_tools_open: bool,
    pub gh_stack_tree_open: bool,
    pub gh_stack_busy: bool,
    pub gh_deployments_open: bool,
    pub gh_deployments_busy: bool,
    pub gh_deployments: Vec<github::GhDeploymentSummary>,
    pub gh_rulesets_open: bool,
    pub gh_rulesets_busy: bool,
    pub gh_rulesets: Vec<github::GhRepoRulesetSummary>,
    pub gh_insights_open: bool,
    pub gh_insights_busy: bool,
    pub gh_repo_insights: Option<github::RepoHealthReport>,
    pub gh_timeline_target: Option<u64>,
    pub gh_timeline_busy: bool,
    pub gh_timeline_events: Vec<github::GhTimelineEvent>,
    pub gh_recents_open: bool,
    pub code_review_host: github::CodeReviewHost,
    pub code_review_remote_available: bool,
    pub code_review_inbox_section: github::PrInboxSection,
    pub gitlab_mrs: Vec<github::GhPrSummary>,
    pub code_review_selected_pr: Option<u64>,
    pub code_review_right_tab: u8,
    pub cr_inline_comment_target: Option<(String, usize)>,
    pub cr_inline_comment_input: Option<Entity<InputState>>,
    pub cr_label_filter_input: Option<Entity<InputState>>,
    pub cr_label_popover_open: bool,
    pub cr_show_collapsed_tests: bool,
    pub cr_more_popover_open: bool,
    pub cr_inbox_more_open: bool,
    pub cr_ai_loading: bool,
}

pub struct GitToolsState {
    pub git_hook_status: cnx_runtime::git_hooks::LocalGitHookStatus,
    pub git_hook_cmd_input: Entity<InputState>,
    pub git_hook_secrets: bool,
    pub git_hook_notice: String,
    pub blame_visible: bool,
    pub blame_lines: Vec<review::GitBlameLine>,
    pub blame_ownership: Vec<review::BlameAuthorStat>,
    pub git_graph_entries: Vec<review::GitGraphEntry>,
    pub git_reflog_entries: Vec<review::GitReflogEntry>,
    pub git_history_subtab: u8,
    pub commit_diff_preview: Option<review::CommitDiffDetail>,
    pub commit_diff_loading: bool,
    pub file_history_visible: bool,
    pub file_history_loading: bool,
    pub file_history_entries: Vec<review::GitFileHistoryEntry>,
    pub file_history_diff_preview: Option<(String, String)>,
    pub git_remotes: Vec<review::GitRemoteEntry>,
    pub git_remote_name_input: Option<Entity<InputState>>,
    pub git_remote_url_input: Option<Entity<InputState>>,
    pub git_squash_count_input: Option<Entity<InputState>>,
    pub git_squash_msg_input: Option<Entity<InputState>>,
    pub git_log_search_input: Option<Entity<InputState>>,
    pub git_log_search_mode: review::GitLogSearchMode,
    pub git_log_search_hits: Vec<review::GitLogSearchHit>,
    pub git_log_search_busy: bool,
    pub worktree_compare_report: Option<review::WorktreeCompareReport>,
    pub worktree_compare_busy: bool,
    pub staged_secret_findings: Vec<review::StagedSecretFinding>,
    pub staged_secret_scan_done: bool,
    pub staged_secret_scan_busy: bool,
    pub git_compare_base_input: Option<Entity<InputState>>,
    pub git_compare_head_input: Option<Entity<InputState>>,
    pub git_compare_report: Option<review::RefCompareReport>,
    pub git_compare_busy: bool,
    pub git_ignore_explanation: Option<String>,
    pub git_ignore_source_jump: Option<(String, usize)>,
    pub git_identity_open: bool,
    pub git_identity_config: Option<review::GitIdentityConfig>,
    pub git_identity_name_input: Option<Entity<InputState>>,
    pub git_identity_email_input: Option<Entity<InputState>>,
    pub git_identity_gpgsign: bool,
    pub git_identity_busy: bool,
    pub codeowners_suggested: Vec<String>,
    pub codeowners_source: Option<String>,
    pub confirm_force_lease_push: bool,
    pub projects_status_open: bool,
    pub projects_status_busy: bool,
    pub projects_status_rows: Vec<review::ProjectGitStatusSummary>,
    pub git_bisect_state: review::GitBisectState,
    pub git_bisect_bad_input: Option<Entity<InputState>>,
    pub git_bisect_good_input: Option<Entity<InputState>>,
    pub git_bisect_cmd_input: Option<Entity<InputState>>,
    pub git_bisect_busy: bool,
    pub git_autosquash_base_input: Option<Entity<InputState>>,
    pub confirm_restore_file_ref: Option<(String, String)>,
    pub git_bloat_open: bool,
    pub git_bloat_busy: bool,
    pub git_large_blobs: Vec<review::GitLargeBlobEntry>,
    pub git_staged_large_files: Vec<(String, u64)>,
}

pub struct ReviewUiState {
    pub review_visible: bool,
    pub review_search: Entity<InputState>,
    pub review_files_scroll: ScrollHandle,
    pub review_comment_target: Option<(String, usize)>,
    pub review_comment_input: Entity<InputState>,
    pub review_commit_input: Entity<InputState>,
    pub review_pr_title_input: Entity<InputState>,
    pub review_action_busy: bool,
    pub review_action_notice: String,
    pub ai_commit_busy: bool,
    pub review_all_files_mode: bool,
    pub review_collapsed_files: HashSet<String>,
    pub review_manually_expanded_files: HashSet<String>,
    pub review_all_diffs: HashMap<String, Vec<review::DiffHunk>>,
    pub review_patch_path_input: Entity<InputState>,
    pub review_image_path: Option<String>,
    pub review_image_before: Option<Arc<gpui_kit::Image>>,
    pub review_image_after: Option<Arc<gpui_kit::Image>>,
    pub ai_review_findings: Vec<review::AiReviewFinding>,
    pub ai_review_session_id: Option<String>,
    pub ai_review_notice: String,
    pub review_highlight_line: Option<(String, usize)>,
    pub review_turn_id: Option<String>,
    pub stash_msg_input: Entity<InputState>,
    pub stash_diff_preview: String,
    pub review_custom_base_ref: Option<String>,
    pub review_inline_edit_open: bool,
    pub review_inline_editor_input: Entity<TextareaState>,
    pub review_new_branch_input: Entity<InputState>,
    pub review_new_tag_input: Option<Entity<InputState>>,
    pub review_diff_search_input: Entity<InputState>,
    pub review_file_filter_input: Entity<InputState>,
    pub review_rebase_in_progress: bool,
    pub review_rename_branch_input: Entity<InputState>,
    pub review_advanced_git_open: bool,
    pub side_pane_detached: bool,
    pub side_pane_focus: FocusHandle,
}

impl StateSlot for GitHubState {
    const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
}

impl StateSlot for GitToolsState {
    const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
}

impl StateSlot for ReviewUiState {
    const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
}

/// Switches the active code-review hosting provider (`GitHub` / `GitLab`), clears the stale
/// selection, and returns `true` when the inbox should be refreshed.
pub fn dispatch_switch_code_review_host(
    current_host: &mut CodeReviewHost,
    selected_pr: &mut Option<u64>,
    next_host: CodeReviewHost,
    host: &mut dyn ReviewHost,
) -> bool {
    if *current_host == next_host {
        return false;
    }
    *current_host = next_host;
    *selected_pr = None;
    host.bump_epochs(DOMAIN_REVIEW);
    true
}

/// Updates the active PR/MR inbox section and returns `true` when the inbox should be refreshed.
pub fn dispatch_select_code_review_inbox_section(
    current_section: &mut PrInboxSection,
    next_section: PrInboxSection,
    host: &mut dyn ReviewHost,
) -> bool {
    *current_section = next_section;
    host.bump_epochs(DOMAIN_REVIEW);
    matches!(
        next_section,
        PrInboxSection::Assigned | PrInboxSection::TeamReview | PrInboxSection::Authored
    )
}

/// Formats accumulated inline review comments, clears the list, and emits a prompt submission
/// effect through `ReviewHost` so the review crate never mutates the composer directly.
pub fn dispatch_send_review_comments_to_agent(
    comments: &mut Vec<review::ReviewComment>,
    host: &mut dyn ReviewHost,
) -> bool {
    if comments.is_empty() || host.shell().is_executing {
        return false;
    }
    let prompt = review::format_review_comments_prompt(comments);
    comments.clear();
    host.dispatch_ai_review(prompt);
    host.bump_epochs(DOMAIN_REVIEW | DOMAIN_COMPOSER);
    true
}

/// Records a recently visited PR/MR through `ReviewHost` and requests session persistence.
pub fn dispatch_record_recent_pr(
    selected_pr: &mut Option<u64>,
    repo_slug: &str,
    pr_number: u64,
    host: &mut dyn ReviewHost,
) {
    *selected_pr = Some(pr_number);
    host.record_recent_pr(repo_slug, pr_number);
    host.persist_active_session();
    host.bump_epochs(DOMAIN_REVIEW);
}

#[cfg(test)]
mod tests {
    use super::{
        dispatch_record_recent_pr, dispatch_select_code_review_inbox_section,
        dispatch_send_review_comments_to_agent, dispatch_switch_code_review_host,
    };
    use cnx_app::github::{CodeReviewHost, PrInboxSection};
    use cnx_app::review::ReviewComment;
    use cnx_desktop_kernel::{
        DesktopHost, HostEffectSink, KernelEffect, ReviewHost, ShellSnapshot, DOMAIN_COMPOSER,
        DOMAIN_REVIEW,
    };

    struct TestReviewHost {
        snap: ShellSnapshot,
        effects: Vec<KernelEffect>,
    }

    impl HostEffectSink for TestReviewHost {
        fn emit(&mut self, effect: KernelEffect) {
            self.effects.push(effect);
        }
    }

    impl DesktopHost for TestReviewHost {
        fn shell(&self) -> &ShellSnapshot {
            &self.snap
        }
    }

    impl ReviewHost for TestReviewHost {}

    #[test]
    fn host_switch_and_inbox_section_bump_review_epoch() {
        let mut host = TestReviewHost {
            snap: ShellSnapshot::default(),
            effects: Vec::new(),
        };
        let mut cur_host = CodeReviewHost::GitHub;
        let mut selected = Some(42);
        assert!(dispatch_switch_code_review_host(
            &mut cur_host,
            &mut selected,
            CodeReviewHost::GitLab,
            &mut host
        ));
        assert_eq!(cur_host, CodeReviewHost::GitLab);
        assert_eq!(selected, None);
        assert!(!dispatch_switch_code_review_host(
            &mut cur_host,
            &mut selected,
            CodeReviewHost::GitLab,
            &mut host
        ));

        let mut sec = PrInboxSection::Assigned;
        assert!(dispatch_select_code_review_inbox_section(
            &mut sec,
            PrInboxSection::TeamReview,
            &mut host
        ));
        assert_eq!(
            host.effects,
            vec![
                KernelEffect::BumpEpochs(DOMAIN_REVIEW),
                KernelEffect::BumpEpochs(DOMAIN_REVIEW),
            ]
        );
    }

    #[test]
    fn send_review_comments_respects_executing_guard_and_emits_prompt() {
        let mut comments = vec![ReviewComment {
            id: "c1".into(),
            file_path: "src/main.rs".into(),
            line_number: 12,
            line_content: "foo()".into(),
            body: "handle error".into(),
        }];
        let mut busy_host = TestReviewHost {
            snap: ShellSnapshot {
                is_executing: true,
                ..ShellSnapshot::default()
            },
            effects: Vec::new(),
        };
        assert!(!dispatch_send_review_comments_to_agent(
            &mut comments,
            &mut busy_host
        ));
        assert_eq!(comments.len(), 1);

        let mut idle_host = TestReviewHost {
            snap: ShellSnapshot::default(),
            effects: Vec::new(),
        };
        assert!(dispatch_send_review_comments_to_agent(
            &mut comments,
            &mut idle_host
        ));
        assert!(comments.is_empty());
        assert_eq!(idle_host.effects.len(), 2);
        assert!(matches!(
            &idle_host.effects[0],
            KernelEffect::SubmitPrompt { prompt, focus_composer: true } if prompt.contains("handle error")
        ));
        assert_eq!(
            idle_host.effects[1],
            KernelEffect::BumpEpochs(DOMAIN_REVIEW | DOMAIN_COMPOSER)
        );
    }

    #[test]
    fn record_recent_pr_updates_selection_and_buffers_effects() {
        let mut selected = None;
        let mut host = TestReviewHost {
            snap: ShellSnapshot::default(),
            effects: Vec::new(),
        };
        dispatch_record_recent_pr(&mut selected, "org/repo", 99, &mut host);
        assert_eq!(selected, Some(99));
        assert_eq!(
            host.effects,
            vec![
                KernelEffect::RecordRecentPr {
                    repo_slug: "org/repo".into(),
                    pr_number: 99,
                },
                KernelEffect::PersistActiveSession,
                KernelEffect::BumpEpochs(DOMAIN_REVIEW),
            ]
        );
    }
}
