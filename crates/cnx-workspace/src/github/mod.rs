mod actions;
mod export;
mod gitlab;
mod issues;
mod prs;
pub mod review_flow;
mod security;
mod share_bundle;

pub use review_flow::{
    format_pr_review_preset_directive, resolve_stacked_pr_neighbors, CiAutofixLoopState,
    CiAutofixPhase, PrViewedLedger, ReviewNoisePreset, StackedPrNeighbors,
};
pub use share_bundle::{
    build_turn_selective_share_bundle, collect_session_turn_ranges, import_shared_session_bundle,
    stage_static_preview_site, ShareAccessMode, SharePreflightReport, StagedStaticPreviewSite,
    TurnSelectiveShareBundle,
};

pub use gitlab::{
    detect_code_review_host, detect_code_review_host_opt, fetch_gitlab_mr_diff,
    fetch_gitlab_mr_head_sha, fetch_gitlab_mr_notes, list_github_prs_for_inbox,
    list_gitlab_open_mrs, parse_glab_mr_head_sha_json, parse_glab_mr_list_json,
    parse_glab_mr_notes_json, split_unified_diff_by_file, submit_gitlab_mr_line_note,
    submit_gitlab_mr_note, toggle_gitlab_mr_label, viewed_pr_revision_key, CodeReviewHost,
    PrInboxSection,
};

pub use actions::{
    apply_deployment_status_json, audit_local_workflows, audit_workflow_yaml, cancel_workflow_run,
    delete_actions_cache, delete_repo_variable, discover_local_github_workflows,
    download_workflow_artifact, fetch_pr_check_annotations, fetch_workflow_run_failed_logs,
    fetch_workflow_run_jobs, list_actions_caches, list_repo_deployments, list_repo_environments,
    list_repo_secret_names, list_repo_variables, list_workflow_run_artifacts, list_workflow_runs,
    parse_check_annotations_json, parse_deployments_json, parse_gh_caches_json,
    parse_gh_environments_json, parse_gh_secrets_json, parse_gh_variables_json,
    parse_gh_workflow_runs_json, parse_workflow_artifacts_json, parse_workflow_dispatch_yaml,
    parse_workflow_input_pairs, parse_workflow_run_jobs_json, rerun_failed_workflow,
    set_repo_variable, trigger_workflow_dispatch, trigger_workflow_dispatch_with_inputs,
    GhActionsCacheItem, GhCheckAnnotation, GhDeploymentSummary, GhRepoEnvironment,
    GhRepoSecretMeta, GhRepoVariable, GhWorkflowArtifact, GhWorkflowJob, GhWorkflowRun,
    GhWorkflowStep, LocalWorkflowSpec, WorkflowAuditFinding,
};
pub use export::{
    build_session_export_filename, export_all_sessions_archive_json, export_session_html,
    export_session_html_with_count, export_session_json, export_session_markdown,
    export_session_markdown_with_count, guard_export_panic, import_session_from_json,
    import_sessions_archive_json, redact_secrets_in_text, redact_session_for_sharing,
    render_session_html, render_session_markdown, SessionArchiveBundle,
};
pub use issues::{
    add_discussion_comment, build_issue_edit_args, close_repo_milestone, comment_on_issue,
    create_github_issue, create_repo_label, create_repo_milestone, delete_repo_label,
    discover_issue_templates, edit_issue_metadata, fetch_issue_comments, fetch_issue_timeline,
    format_issue_task_prompt, list_open_issues, list_repo_discussions, list_repo_labels,
    list_repo_milestones, parse_discussions_graphql_json, parse_gh_issue_comments_json,
    parse_gh_issue_list_json, parse_gh_milestones_json, parse_issue_template_markdown,
    parse_issue_timeline_json, parse_repo_labels_json, set_issue_state, GhDiscussionComment,
    GhDiscussionSummary, GhIssueComment, GhIssueSummary, GhIssueTemplate, GhMilestoneSummary,
    GhRepoLabel, GhTimelineEvent,
};
pub use prs::{
    apply_pr_suggestion_to_file, apply_pr_suggestion_to_file_verified, build_ai_pr_draft_prompt,
    build_pr_auto_merge_args, build_pr_edit_args, build_pr_review_payload, build_stacked_pr_tree,
    cascade_update_stacked_prs, checkout_pr_into_worktree, checkout_pr_locally,
    clone_github_repo_with_proxy, collect_branch_pr_context, convert_pr_to_draft,
    detect_github_clone_url, discover_pr_template, edit_pr_metadata, extract_pr_suggestion_block,
    fetch_failed_ci_logs, fetch_pr_commits, fetch_pr_diff, fetch_pr_head_sha,
    fetch_pr_review_comments, fetch_pr_review_thread_map, format_pr_ai_review_prompt,
    list_open_prs, mark_pr_ready, merge_pr, normalize_github_clone_url, parse_gh_pr_list_json,
    parse_gh_review_comments_json, parse_pr_commits_json, poll_github_automation_event,
    post_pr_inline_line_comment, post_pr_review_comment, push_and_create_pr, push_worktree_branch,
    remove_pr_label, reply_to_pr_review_comment, set_pr_auto_merge, set_pr_review_thread_resolved,
    set_pr_state, submit_pr_review, update_pr_branch, DraftPrReviewComment, GhPrCommitItem,
    GhPrReviewComment, GhPrSummary, PrMergeStrategy, PrReviewEvent, StackedPrNode,
};
pub use security::{
    create_github_gist, create_github_release, delete_github_gist, discover_and_parse_codeowners,
    download_release_asset, fetch_branch_protection, fetch_repo_insights,
    format_security_alert_fix_prompt, inspect_local_repo_health, list_github_notifications,
    list_github_releases, list_my_gists, list_release_assets, list_repo_rulesets,
    list_review_requested_prs, list_security_alerts, match_codeowners_for_files,
    parse_branch_protection_json, parse_code_scanning_alerts_json, parse_codeowners,
    parse_dependabot_alerts_json, parse_gh_gist_list_output, parse_gh_notifications_json,
    parse_gh_releases_json, parse_gh_search_json, parse_release_assets_json,
    parse_repo_contributors_json, parse_repo_languages_json, parse_repo_rulesets_json,
    parse_secret_scanning_alerts_json, run_gh_search, upload_release_asset, view_github_gist,
    CodeOwnersRule, GhBranchProtectionSummary, GhGistSummary, GhNotificationItem, GhReleaseAsset,
    GhReleaseSummary, GhRepoRulesetSummary, GhSearchHit, GhSearchKind, GhSecurityAlert,
    RepoHealthReport,
};

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

pub(super) fn run_gh(
    workspace: &Path,
    args: &[&str],
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let mut cmd = Command::new("gh");
    cmd.args(args).current_dir(workspace);
    proxy.apply_to_command(&mut cmd);
    let out = crate::file_browser::run_std_command_bounded(
        &mut cmd,
        "gh",
        std::time::Duration::from_secs(30),
        4 * 1024 * 1024,
    )
    .context("Failed to launch `gh` CLI (ensure GitHub CLI is installed and authenticated)")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "gh {} failed: {}",
            args.join(" "),
            if stderr.is_empty() {
                "unknown error"
            } else {
                &stderr
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(super) fn fetch_owner_repo(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<(String, String)> {
    let raw = run_gh(
        workspace,
        &[
            "repo",
            "view",
            "--json",
            "owner,name",
            "-q",
            ".owner.login + \"/\" + .name",
        ],
        proxy,
    )?;
    let (owner, name) = raw.trim().split_once('/').ok_or_else(|| {
        anyhow::anyhow!("Unable to resolve GitHub owner/repo from `gh repo view`")
    })?;
    Ok((owner.to_string(), name.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::Message;
    use cnx_protocol::Session;

    #[test]
    fn parses_gh_pr_issue_and_comments_json() {
        let prs_raw = r#"[{
            "number": 42,
            "title": "Fix sandbox rules",
            "author": {"login": "alice"},
            "headRefName": "fix/sandbox",
            "baseRefName": "main",
            "state": "OPEN",
            "isDraft": false,
            "url": "https://github.com/org/repo/pull/42",
            "reviewDecision": "CHANGES_REQUESTED",
            "statusCheckRollup": [{"conclusion": "FAILURE"}]
        }]"#;
        let prs = parse_gh_pr_list_json(prs_raw).unwrap();
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0].number, 42);
        assert_eq!(prs[0].checks_summary, "1/1 failed");

        let issues_raw = r#"[{
            "number": 9,
            "title": "Add dark mode",
            "author": {"login": "bob"},
            "labels": [{"name": "enhancement"}],
            "state": "OPEN",
            "url": "https://github.com/org/repo/issues/9",
            "body": "Details"
        }]"#;
        let issues = parse_gh_issue_list_json(issues_raw).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].labels, vec!["enhancement"]);

        let comments_raw = r#"[{
            "id": 1001,
            "user": {"login": "reviewer"},
            "path": "src/main.rs",
            "line": 12,
            "body": "Handle None here"
        }]"#;
        let comments = parse_gh_review_comments_json(comments_raw).unwrap();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].line, Some(12));

        let runs_raw = r#"[{
            "databaseId": 99123,
            "workflowName": "Nightly Check",
            "displayTitle": "chore: nightly check",
            "headBranch": "main",
            "status": "completed",
            "conclusion": "failure",
            "url": "https://github.com/org/repo/actions/runs/99123",
            "createdAt": "2026-12-05T10:00:00Z"
        }]"#;
        let runs = parse_gh_workflow_runs_json(runs_raw).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].database_id, 99123);
        assert_eq!(runs[0].conclusion, "failure");

        let (url, name) = normalize_github_clone_url("openai/codex").unwrap();
        assert_eq!(url, "https://github.com/openai/codex.git");
        assert_eq!(name, "codex");
        let (url2, name2) =
            normalize_github_clone_url("https://github.com/rust-lang/rust.git").unwrap();
        assert_eq!(name2, "rust");
        assert!(url2.contains("rust-lang/rust"));
        let (url3, name3) =
            normalize_github_clone_url("https://github.com/rust-lang/rust/tree/main").unwrap();
        assert_eq!(url3, "https://github.com/rust-lang/rust.git");
        assert_eq!(name3, "rust");
        let (url4, name4) = normalize_github_clone_url("github.com/openai/codex").unwrap();
        assert_eq!(url4, "https://github.com/openai/codex.git");
        assert_eq!(name4, "codex");
    }

    #[test]
    fn detects_github_clone_urls_with_high_precision() {
        assert_eq!(
            detect_github_clone_url("https://github.com/rust-lang/rust"),
            Some((
                "https://github.com/rust-lang/rust.git".into(),
                "rust-lang/rust".into()
            ))
        );
        assert_eq!(
            detect_github_clone_url("https://github.com/rust-lang/rust.git"),
            Some((
                "https://github.com/rust-lang/rust.git".into(),
                "rust-lang/rust".into()
            ))
        );
        assert_eq!(
            detect_github_clone_url("https://github.com/rust-lang/rust/tree/main/compiler"),
            Some((
                "https://github.com/rust-lang/rust.git".into(),
                "rust-lang/rust".into()
            ))
        );
        assert_eq!(
            detect_github_clone_url("github.com/openai/codex"),
            Some((
                "https://github.com/openai/codex.git".into(),
                "openai/codex".into()
            ))
        );
        assert_eq!(
            detect_github_clone_url("git@github.com:openai/codex.git"),
            Some((
                "git@github.com:openai/codex.git".into(),
                "openai/codex".into()
            ))
        );
        assert_eq!(
            detect_github_clone_url("git@github.com:openai/codex"),
            Some((
                "git@github.com:openai/codex.git".into(),
                "openai/codex".into()
            ))
        );

        assert_eq!(
            detect_github_clone_url("https://github.com/settings/tokens"),
            None
        );
        assert_eq!(detect_github_clone_url("openai/codex"), None);
        assert_eq!(detect_github_clone_url("/Users/dev/my-project"), None);
        assert_eq!(
            detect_github_clone_url("https://github.com/rust-lang/rust extra"),
            None
        );
    }

    #[test]
    fn exports_session_markdown_json_and_escaped_html() {
        let mut s = Session::new("s-exp", "Export <script>alert(1)</script>");
        s.messages.push(Message::user("Explain diff"));
        s.messages
            .push(Message::assistant("Here is <b>bold</b> summary."));
        s.messages.push(Message::tool_result(
            "tc-1",
            "bash",
            "ok <img onerror=x>",
            false,
        ));
        let md = export_session_markdown(&s);
        assert!(md.contains("## User\n\nExplain diff"));
        let json = export_session_json(&s).unwrap();
        assert!(json.contains("s-exp"));
        let html = export_session_html(&s);
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(
            html.contains("<details class=\"tool-card\"><summary>Tool Result: bash (ok)</summary>")
        );
        assert!(!html.contains("<script>alert(1)"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("<img onerror=x>"));
    }

    #[test]
    fn builds_pr_review_payload_and_issue_review_prompts() {
        let payload = build_pr_review_payload(
            PrReviewEvent::RequestChanges,
            "Please add edge-case tests.",
            &[DraftPrReviewComment {
                path: "src/lib.rs".into(),
                line: 42,
                body: "Missing empty-input guard".into(),
            }],
        );
        assert_eq!(payload["event"], "REQUEST_CHANGES");
        assert_eq!(payload["comments"][0]["line"], 42);

        let issue = GhIssueSummary {
            number: 88,
            title: "Fix proxy clone".into(),
            author: "alice".into(),
            labels: vec!["bug".into()],
            state: "OPEN".into(),
            url: "https://github.com/org/repo/issues/88".into(),
            body: "Clone should use proxy config.".into(),
        };
        let prompt = format_issue_task_prompt(&issue);
        assert!(prompt.contains("Closes #88"));
        assert!(prompt.contains("Fix proxy clone"));
        assert_eq!(PrMergeStrategy::Squash.cli_flag(), "--squash");
        assert!(build_ai_pr_draft_prompt("feat/x", "main", "+foo").contains("feat/x"));
    }

    #[test]
    fn parses_check_annotations_json() {
        let raw = r#"[
            {"path":"src/lib.rs","start_line":14,"end_line":16,"annotation_level":"failure","title":"Clippy","message":"unused variable"},
            {"path":"","start_line":1,"end_line":1,"annotation_level":"notice","title":"","message":""}
        ]"#;
        let parsed = parse_check_annotations_json(raw).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].path, "src/lib.rs");
        assert_eq!(parsed[0].start_line, 14);
        assert_eq!(parsed[0].annotation_level, "failure");
        assert_eq!(parsed[0].title, "Clippy");
    }

    #[test]
    fn discovers_repository_pr_template() {
        let dir = tempfile::tempdir().unwrap();
        assert!(discover_pr_template(dir.path()).is_none());
        let gh_dir = dir.path().join(".github");
        std::fs::create_dir_all(&gh_dir).unwrap();
        std::fs::write(
            gh_dir.join("pull_request_template.md"),
            "## Summary\n- [ ] Tests added\n",
        )
        .unwrap();
        let tpl = discover_pr_template(dir.path()).unwrap();
        assert!(tpl.contains("Tests added"));
    }

    #[test]
    fn extracts_and_applies_pr_suggestion_block() {
        let comment = "Please fix typo:\n```suggestion\nlet answer = 42;\n```\nThanks!";
        let sug = extract_pr_suggestion_block(comment).unwrap();
        assert_eq!(sug, "let answer = 42;");

        let cjk_comment = "中文前缀行超出十三个字节也不会崩溃\n```suggestion\nfix()\n```";
        assert_eq!(
            extract_pr_suggestion_block(cjk_comment).as_deref(),
            Some("fix()")
        );

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("main.rs"),
            "fn main() {\n    let answer = 0;\n}\n",
        )
        .unwrap();
        apply_pr_suggestion_to_file(dir.path(), "main.rs", 2, &format!("    {sug}")).unwrap();
        let after = std::fs::read_to_string(dir.path().join("main.rs")).unwrap();
        assert!(after.contains("    let answer = 42;"));
        assert!(apply_pr_suggestion_to_file(dir.path(), "../evil.rs", 1, "x").is_err());
    }

    #[test]
    fn verified_pr_suggestion_requires_matching_original_lines() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("main.rs"),
            "fn main() {
    let a = 1;
    let b = 2;
}
",
        )
        .unwrap();
        let expected = vec!["    let a = 1;".to_string(), "    let b = 2;".to_string()];
        apply_pr_suggestion_to_file_verified(
            dir.path(),
            "main.rs",
            2,
            3,
            "    let a = 10;\n    let b = 20;\n    let c = 30;",
            &expected,
        )
        .unwrap();
        let after = std::fs::read_to_string(dir.path().join("main.rs")).unwrap();
        assert!(after.contains("let c = 30;"));
        assert!(after.ends_with('\n'));

        // Stale snapshot must not overwrite the now-changed file.
        let err = apply_pr_suggestion_to_file_verified(
            dir.path(),
            "main.rs",
            2,
            3,
            "    let a = 99;",
            &expected,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("no longer matches"), "unexpected err: {err}");

        // Snapshot length must match the declared line range.
        assert!(apply_pr_suggestion_to_file_verified(
            dir.path(),
            "main.rs",
            2,
            3,
            "    let a = 99;",
            &expected[..1],
        )
        .is_err());
    }

    #[test]
    fn parses_issue_comments_and_releases_json() {
        let ic_raw = r#"{"comments":[{"id":11,"author":{"login":"bob"},"body":"Reproduced locally","createdAt":"2026-01-02T00:00:00Z"},{"id":12,"author":{"login":"a"},"body":"   "}]}"#;
        let comments = parse_gh_issue_comments_json(ic_raw).unwrap();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].author, "bob");
        assert_eq!(comments[0].body, "Reproduced locally");

        let rel_raw = r#"[{"tagName":"v1.2.0","name":"Release 1.2","isDraft":true,"isPrerelease":false,"publishedAt":"","url":"https://example.com/r/1.2"}]"#;
        let releases = parse_gh_releases_json(rel_raw).unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].tag_name, "v1.2.0");
        assert!(releases[0].is_draft);
    }

    #[test]
    fn imports_exported_session_and_discovers_workflow_dispatch_inputs() {
        let mut sess = Session::new("s-orig", "Exported Session");
        sess.messages.push(Message::user("hello export"));
        let json = export_session_json(&sess).unwrap();
        let imported = import_session_from_json(&json).unwrap();
        assert_eq!(imported.title, "Exported Session");
        assert_eq!(imported.messages.len(), 1);
        assert!(import_session_from_json("{bad json").is_err());

        let yaml = r#"
name: Deploy Preview
on:
  workflow_dispatch:
    inputs:
      env:
        description: Target env
        default: staging
      dry_run:
        default: "false"
"#;
        let spec = parse_workflow_dispatch_yaml("deploy.yml", yaml);
        assert_eq!(spec.name, "Deploy Preview");
        assert!(spec.has_dispatch);
        assert_eq!(
            spec.inputs,
            vec![
                ("env".to_string(), "staging".to_string()),
                ("dry_run".to_string(), "false".to_string()),
            ]
        );
        assert_eq!(
            parse_workflow_input_pairs("env=prod, dry_run=true"),
            vec![
                ("env".to_string(), "prod".to_string()),
                ("dry_run".to_string(), "true".to_string()),
            ]
        );
    }

    #[test]
    fn builds_pr_edit_args_and_parses_security_alerts_and_notifications() {
        assert!(build_pr_edit_args(12, &[], &[], &[]).is_err());
        let args = build_pr_edit_args(
            12,
            &["bug".into(), " urgent ".into()],
            &["@alice".into()],
            &[],
        )
        .unwrap();
        assert_eq!(
            args,
            vec![
                "pr",
                "edit",
                "12",
                "--add-label",
                "bug,urgent",
                "--add-reviewer",
                "alice"
            ]
        );

        let dep_json = r#"[{
            "number": 7,
            "html_url": "https://github.com/org/repo/security/dependabot/7",
            "security_advisory": {"severity": "HIGH", "summary": "Prototype pollution"},
            "dependency": {"package": {"name": "lodash"}, "manifest_path": "package-lock.json"}
        }]"#;
        let dep = parse_dependabot_alerts_json(dep_json);
        assert_eq!(dep.len(), 1);
        assert_eq!(dep[0].severity, "high");
        assert_eq!(dep[0].package_or_rule, "lodash");
        assert!(format_security_alert_fix_prompt(&dep[0]).contains("Prototype pollution"));

        let cs_json = r#"[{
            "number": 3,
            "html_url": "https://github.com/org/repo/security/code-scanning/3",
            "rule": {"id": "rust/sql-injection", "security_severity_level": "error", "description": "SQL query built from user input"},
            "most_recent_instance": {"location": {"path": "src/db.rs"}}
        }]"#;
        let cs = parse_code_scanning_alerts_json(cs_json);
        assert_eq!(cs.len(), 1);
        assert_eq!(cs[0].path.as_deref(), Some("src/db.rs"));
        assert_eq!(cs[0].package_or_rule, "rust/sql-injection");

        let notif_json = r#"[{
            "id": "n-1",
            "reason": "review_requested",
            "unread": true,
            "updated_at": "2026-12-06T09:00:00Z",
            "repository": {"full_name": "org/repo"},
            "subject": {
                "title": "Add Wave 14",
                "type": "PullRequest",
                "url": "https://api.github.com/repos/org/repo/pulls/88"
            }
        }]"#;
        let notifs = parse_gh_notifications_json(notif_json);
        assert_eq!(notifs.len(), 1);
        assert_eq!(notifs[0].number, Some(88));
        assert!(notifs[0].unread);
    }

    #[test]
    fn parses_workflow_run_jobs_and_builds_issue_edit_args() {
        let jobs_json = r#"{"jobs":[{
            "name":"build-and-test",
            "status":"completed",
            "conclusion":"failure",
            "steps":[
                {"name":"Checkout","status":"completed","conclusion":"success","number":1},
                {"name":"cargo test","status":"completed","conclusion":"failure","number":2}
            ]
        }]}"#;
        let jobs = parse_workflow_run_jobs_json(jobs_json);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].steps.len(), 2);
        assert_eq!(jobs[0].steps[1].conclusion, "failure");

        assert!(build_issue_edit_args(5, &[], &[]).is_err());
        let args = build_issue_edit_args(5, &["bug".into()], &["@bob".into()]).unwrap();
        assert_eq!(
            args,
            vec![
                "issue",
                "edit",
                "5",
                "--add-label",
                "bug",
                "--add-assignee",
                "bob"
            ]
        );
    }

    #[test]
    fn parses_artifacts_variables_secrets_and_environments_json() {
        let art_raw = r#"{"artifacts":[{"id":77,"name":"dist-macos","size_in_bytes":20480,"expired":false,"created_at":"2026-12-06T01:00:00Z"}]}"#;
        let arts = parse_workflow_artifacts_json(art_raw);
        assert_eq!(arts.len(), 1);
        assert_eq!(arts[0].name, "dist-macos");
        assert_eq!(arts[0].size_in_bytes, 20480);

        let vars_raw =
            r#"[{"name":"DEPLOY_ENV","value":"staging","updatedAt":"2026-12-06T00:00:00Z"}]"#;
        let vars = parse_gh_variables_json(vars_raw);
        assert_eq!(vars.len(), 1);
        assert_eq!(vars[0].name, "DEPLOY_ENV");
        assert_eq!(vars[0].value, "staging");

        let secrets_raw = r#"[{"name":"OPENAI_API_KEY","updatedAt":"2026-12-06T00:00:00Z"}]"#;
        let secrets = parse_gh_secrets_json(secrets_raw);
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0].name, "OPENAI_API_KEY");

        let envs_raw = r#"{"environments":[{"name":"production","html_url":"https://github.com/org/repo/deployments"}]}"#;
        let envs = parse_gh_environments_json(envs_raw);
        assert_eq!(envs.len(), 1);
        assert_eq!(envs[0].name, "production");
    }

    #[test]
    fn discovers_and_parses_issue_template_frontmatter() {
        let dir = tempfile::tempdir().unwrap();
        let tpl_dir = dir.path().join(".github").join("ISSUE_TEMPLATE");
        std::fs::create_dir_all(&tpl_dir).unwrap();
        std::fs::write(
            tpl_dir.join("bug_report.md"),
            "---\nname: \"Bug Report\"\ntitle: \"[Bug]: \"\nlabels: [bug, triage]\n---\n\n## Steps\n1. ...\n",
        )
        .unwrap();

        let tpls = discover_issue_templates(dir.path());
        assert_eq!(tpls.len(), 1);
        assert_eq!(tpls[0].name, "Bug Report");
        assert_eq!(tpls[0].default_title, "[Bug]: ");
        assert_eq!(tpls[0].labels, vec!["bug", "triage"]);
        assert!(tpls[0].body.starts_with("## Steps"));
    }

    #[test]
    fn roundtrips_all_sessions_archive_bundle() {
        let mut s1 = Session::new("s-1", "Alpha");
        s1.messages.push(Message::user("hi"));
        let s2 = Session::new("s-2", "Beta");
        let raw = export_all_sessions_archive_json(&[s1, s2]).unwrap();
        let restored = import_sessions_archive_json(&raw).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0].id, "s-1");
        assert_eq!(restored[1].title, "Beta");
        assert!(import_sessions_archive_json(
            "{\"schema_version\":0,\"exported_at\":\"\",\"sessions\":[]}"
        )
        .is_err());
    }

    #[test]
    fn parses_gists_pr_commits_auto_merge_branch_protection_secret_scanning_and_milestones() {
        let gists_raw = "abc123def456\tDebug notes\t2 files\tsecret\t2026-12-06T01:00:00Z\n";
        let gists = parse_gh_gist_list_output(gists_raw);
        assert_eq!(gists.len(), 1);
        assert_eq!(gists[0].id, "abc123def456");
        assert_eq!(gists[0].visibility, "secret");

        let commits_raw = r#"{"commits":[{"oid":"0123456789abcdef","messageHeadline":"feat: add panel","authors":[{"login":"alice"}],"committedDate":"2026-12-06T02:00:00Z"}]}"#;
        let commits = parse_pr_commits_json(commits_raw);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].oid_short, "0123456");
        assert_eq!(commits[0].author, "alice");
        assert_eq!(
            build_pr_auto_merge_args(42, PrMergeStrategy::Squash, true),
            vec!["pr", "merge", "42", "--auto", "--squash"]
        );
        assert_eq!(
            build_pr_auto_merge_args(42, PrMergeStrategy::Squash, false),
            vec!["pr", "merge", "42", "--disable-auto"]
        );

        let bp_raw = r#"{
            "required_pull_request_reviews": {"required_approving_review_count": 2},
            "required_status_checks": {"contexts": ["ci/test", "ci/lint"]},
            "enforce_admins": {"enabled": true},
            "allow_force_pushes": {"enabled": false}
        }"#;
        let bp = parse_branch_protection_json("main", bp_raw).unwrap();
        assert_eq!(bp.required_approvals, 2);
        assert_eq!(bp.required_checks, vec!["ci/test", "ci/lint"]);
        assert!(bp.enforce_admins);
        assert!(!bp.allow_force_pushes);

        let ss_raw = r#"[{"number":9,"secret_type":"github_personal_access_token","secret_type_display_name":"GitHub PAT","html_url":"https://github.com/org/repo/security/secret-scanning/9"}]"#;
        let ss = parse_secret_scanning_alerts_json(ss_raw);
        assert_eq!(ss.len(), 1);
        assert_eq!(ss[0].source, "secret-scanning");
        assert_eq!(ss[0].severity, "critical");

        let ms_raw = r#"[{"number":4,"title":"v2.0 Release","state":"open","open_issues":3,"closed_issues":7,"due_on":"2026-12-31T23:59:59Z","html_url":"https://github.com/org/repo/milestone/4"}]"#;
        let ms = parse_gh_milestones_json(ms_raw);
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].open_issues, 3);
        assert_eq!(ms[0].closed_issues, 7);
        assert_eq!(ms[0].due_on, "2026-12-31");
    }

    #[test]
    fn audits_workflows_and_parses_labels_and_discussions() {
        let bad_yml = r#"
on:
  pull_request_target:
jobs:
  triage:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: echo "${{ github.event.issue.title }}"
"#;
        let findings = audit_workflow_yaml(".github/workflows/triage.yml", bad_yml);
        let ids: Vec<&str> = findings.iter().map(|f| f.rule_id).collect();
        assert!(ids.contains(&"W001"));
        assert!(ids.contains(&"W002"));
        assert!(ids.contains(&"W003"));
        assert!(ids.contains(&"W004"));
        assert!(ids.contains(&"W005"));

        let labels_raw =
            r##"[{"name":"bug","color":"#d73a4a","description":"Something isn't working"}]"##;
        let labels = parse_repo_labels_json(labels_raw);
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].name, "bug");
        assert_eq!(labels[0].color, "d73a4a");

        let disc_raw = r#"{
            "data": {"repository": {"discussions": {"nodes": [{
                "id": "D_kwDO123",
                "number": 14,
                "title": "RFC: Plugin Sandboxing",
                "url": "https://github.com/org/repo/discussions/14",
                "answerChosenAt": null,
                "body": "Proposal body",
                "category": {"name": "Ideas"},
                "author": {"login": "alice"},
                "comments": {"totalCount": 1, "nodes": [
                    {"body": "Looks solid!", "createdAt": "2026-12-06T01:00:00Z", "author": {"login": "bob"}}
                ]}
            }]}}}
        }"#;
        let discs = parse_discussions_graphql_json(disc_raw);
        assert_eq!(discs.len(), 1);
        assert_eq!(discs[0].number, 14);
        assert_eq!(discs[0].category, "Ideas");
        assert_eq!(discs[0].comments.len(), 1);
        assert_eq!(discs[0].comments[0].author, "bob");
    }

    #[test]
    fn parses_and_matches_codeowners_and_search_caches_assets_json() {
        let rules = parse_codeowners(
            "* @default-team\n*.rs @rust-team\n/docs/ @docs-owner\nsrc/auth/** @sec-team @alice\n",
        );
        let matched = match_codeowners_for_files(
            &rules,
            &[
                "src/auth/mod.rs".into(),
                "docs/guide.md".into(),
                "README.txt".into(),
            ],
        );
        assert_eq!(
            matched,
            vec![
                "@alice".to_string(),
                "@default-team".to_string(),
                "@docs-owner".to_string(),
                "@sec-team".to_string(),
            ]
        );

        let code_hits = parse_gh_search_json(
            GhSearchKind::Code,
            r#"[{"path":"src/lib.rs","sha":"0123456789abcdef","repository":{"nameWithOwner":"org/repo"},"url":"https://github.com/org/repo/blob/main/src/lib.rs"}]"#,
        );
        assert_eq!(code_hits.len(), 1);
        assert_eq!(code_hits[0].title, "src/lib.rs");
        assert_eq!(code_hits[0].subtitle, "0123456");

        let caches = parse_gh_caches_json(
            r#"[{"id":42,"key":"cargo-macos-1","ref":"refs/heads/main","sizeInBytes":1048576,"lastAccessedAt":"2026-12-06T00:00:00Z"}]"#,
        );
        assert_eq!(caches.len(), 1);
        assert_eq!(caches[0].id, 42);
        assert_eq!(caches[0].size_in_bytes, 1_048_576);

        let assets = parse_release_assets_json(
            r#"{"assets":[{"name":"codex-native.dmg","size":20480,"downloadCount":17,"url":"https://github.com/org/repo/releases/download/v1/codex-native.dmg"}]}"#,
        );
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].name, "codex-native.dmg");
        assert_eq!(assets[0].download_count, 17);
    }

    #[test]
    fn wave20_stacked_prs_deployments_rulesets_insights_timeline() {
        let mk_pr = |number: u64, head: &str, base: &str| GhPrSummary {
            number,
            title: format!("PR {number}"),
            author: "dev".into(),
            head_ref: head.into(),
            base_ref: base.into(),
            state: "OPEN".into(),
            is_draft: false,
            url: String::new(),
            review_decision: String::new(),
            checks_summary: String::new(),
            labels: Vec::new(),
        };
        let tree = build_stacked_pr_tree(&[
            mk_pr(10, "feat-a", "main"),
            mk_pr(11, "feat-b", "feat-a"),
            mk_pr(12, "feat-c", "feat-b"),
            // cycle protection
            mk_pr(20, "cyc-1", "cyc-2"),
            mk_pr(21, "cyc-2", "cyc-1"),
        ]);
        assert_eq!(tree.len(), 5);
        assert_eq!((tree[0].pr_number, tree[0].depth), (10, 0));
        assert_eq!((tree[1].pr_number, tree[1].depth), (11, 1));
        assert_eq!((tree[2].pr_number, tree[2].depth), (12, 2));

        let mut deps = parse_deployments_json(
            r#"[{"id":77,"environment":"preview","ref":"feat-a","sha":"0123456789ab","created_at":"2026-12-06T00:00:00Z"}]"#,
        )
        .unwrap();
        assert_eq!(deps.len(), 1);
        apply_deployment_status_json(
            &mut deps[0],
            r#"[{"state":"success","environment_url":"https://preview.example.com","log_url":"https://ci.example.com/1"}]"#,
        );
        assert_eq!(deps[0].state, "success");
        assert_eq!(deps[0].target_url, "https://preview.example.com");

        let rulesets = parse_repo_rulesets_json(
            r#"[{"id":9,"name":"protect-main","target":"branch","enforcement":"active","rules":[{"type":"pull_request"},{"type":"required_status_checks"}]}]"#,
        )
        .unwrap();
        assert_eq!(rulesets.len(), 1);
        assert_eq!(
            rulesets[0].rules,
            vec!["pull_request", "required_status_checks"]
        );

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("README.md"), "# Hi").unwrap();
        std::fs::create_dir_all(dir.path().join(".github/workflows")).unwrap();
        std::fs::write(dir.path().join(".github/workflows/ci.yml"), "name: CI").unwrap();
        let health = inspect_local_repo_health(dir.path());
        assert!(health.score_pct >= 25);
        assert_eq!(
            parse_repo_languages_json(r#"{"Rust":80,"Shell":20}"#)[0].0,
            "Rust"
        );
        assert_eq!(
            parse_repo_contributors_json(r#"[{"login":"alice","contributions":12}]"#),
            vec![("alice".to_string(), 12)]
        );

        let tl = parse_issue_timeline_json(
            r#"[
              {"event":"labeled","actor":{"login":"bot"},"created_at":"t1","label":{"name":"bug"}},
              {"event":"cross-referenced","actor":{"login":"alice"},"created_at":"t2","source":{"issue":{"number":88,"title":"Fix root cause"}}},
              {"event":"referenced","actor":{"login":"alice"},"created_at":"t3","commit_id":"deadbeef1234"}
            ]"#,
        )
        .unwrap();
        assert_eq!(tl.len(), 3);
        assert_eq!(tl[1].detail, "#88 Fix root cause");
        assert_eq!(tl[2].detail, "commit deadbee");
    }

    #[cfg(unix)]
    #[test]
    fn apply_pr_suggestion_rejects_symlink_escape() {
        use std::os::unix::fs::symlink;

        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret_out = outside.path().join("outside.txt");
        std::fs::write(&secret_out, "secret").unwrap();
        symlink(&secret_out, ws.path().join("link.txt")).unwrap();

        assert!(apply_pr_suggestion_to_file(ws.path(), "link.txt", 1, "x").is_err());
        assert_eq!(std::fs::read_to_string(&secret_out).unwrap(), "secret");
    }

    #[test]
    fn parses_slurped_pr_comments_and_rejects_asset_globs() {
        let slurped = r#"[
            [{"id": 1, "user": {"login": "a"}, "path": "x.rs", "line": 3, "body": "one"}],
            [{"id": 2, "user": {"login": "b"}, "path": "y.rs", "line": 4, "body": "two"}]
        ]"#;
        let parsed = parse_gh_review_comments_json(slurped).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, 1);
        assert_eq!(parsed[1].id, 2);

        let dir = tempfile::tempdir().unwrap();
        let proxy = cnx_providers::ProxyConfig::default();
        assert!(download_release_asset(dir.path(), "v1.0", "*.tar.gz", &proxy).is_err());
        assert!(download_release_asset(dir.path(), "v1.0", "app[0].zip", &proxy).is_err());
        assert!(download_release_asset(dir.path(), "v1.0", "..", &proxy).is_err());
        assert!(download_release_asset(dir.path(), "..", "app.zip", &proxy).is_err());
    }
}
