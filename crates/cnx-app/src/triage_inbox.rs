//! Cross-project Needs-You Triage Command Center (`triage_inbox`).
//!
//! Aggregates actionable items across all registered `ProjectRegistryStore` repositories and
//! live executing runs, strictly ordered by developer decision urgency:
//! 1. `PendingDecision` — blocked on tool approval or user clarification question
//! 2. `ReadyToReview` — completed file edits or unmerged worktree changes awaiting diff review
//! 3. `FailedRun` — session tool/turn errors or failed scheduled automation runs
//! 4. `AutomationDelivery` — unread background scheduled automation deliverables

use crate::desktop_state::{state_root, ProjectRegistryStore, Store};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriageUrgency {
    PendingDecision = 0,
    ReadyToReview = 1,
    FailedRun = 2,
    AutomationDelivery = 3,
}

impl TriageUrgency {
    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::PendingDecision => ("待我决策", "Needs Decision"),
            Self::ReadyToReview => ("待审阅变更", "Ready to Review"),
            Self::FailedRun => ("执行异常", "Failed Run"),
            Self::AutomationDelivery => ("后台定时产出", "Scheduled Output"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossProjectTriageItem {
    pub urgency: TriageUrgency,
    pub workspace_dir: PathBuf,
    pub workspace_name: String,
    pub session_id: String,
    pub title: String,
    pub detail: String,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRunTriageOverlay {
    pub workspace_dir: PathBuf,
    pub session_id: String,
    pub title: String,
    pub awaiting_approval_or_question: bool,
    pub detail: String,
    pub error: Option<String>,
    pub updated_at_ms: i64,
}

fn workspace_display_label(path: &Path, explicit_name: Option<&str>) -> String {
    if let Some(n) = explicit_name.map(str::trim).filter(|s| !s.is_empty()) {
        return n.to_string();
    }
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

fn normalize_ms(ts: i64) -> i64 {
    if ts > 0 && ts < 10_000_000_000 {
        ts.saturating_mul(1000)
    } else {
        ts
    }
}

/// Collects and urgency-sorts actionable items across all registered projects in `state_root_dir`
/// plus `extra_workspaces` and live in-memory `live_overlays`.
pub fn collect_cross_project_triage_inbox_in_root(
    state_root_dir: &Path,
    extra_workspaces: &[PathBuf],
    live_overlays: &[LiveRunTriageOverlay],
    max_items: usize,
) -> Vec<CrossProjectTriageItem> {
    let cap = max_items.max(1);
    let mut items: Vec<CrossProjectTriageItem> = Vec::new();
    let mut seen_session_keys: HashSet<(PathBuf, String)> = HashSet::new();

    // 1. Live in-memory overlays (pending approvals/questions or active run errors)
    for ov in live_overlays {
        let ws_name = workspace_display_label(&ov.workspace_dir, None);
        if ov.awaiting_approval_or_question {
            seen_session_keys.insert((ov.workspace_dir.clone(), ov.session_id.clone()));
            items.push(CrossProjectTriageItem {
                urgency: TriageUrgency::PendingDecision,
                workspace_dir: ov.workspace_dir.clone(),
                workspace_name: ws_name,
                session_id: ov.session_id.clone(),
                title: ov.title.clone(),
                detail: ov.detail.clone(),
                updated_at_ms: normalize_ms(ov.updated_at_ms),
                automation_id: None,
            });
        } else if let Some(ref err) = ov.error {
            seen_session_keys.insert((ov.workspace_dir.clone(), ov.session_id.clone()));
            items.push(CrossProjectTriageItem {
                urgency: TriageUrgency::FailedRun,
                workspace_dir: ov.workspace_dir.clone(),
                workspace_name: ws_name,
                session_id: ov.session_id.clone(),
                title: ov.title.clone(),
                detail: err.clone(),
                updated_at_ms: normalize_ms(ov.updated_at_ms),
                automation_id: None,
            });
        }
    }

    // 2. Discover candidate workspaces from ProjectRegistryStore + extra_workspaces
    let mut candidates: Vec<(PathBuf, Option<String>)> = Vec::new();
    if let Ok(reg) = ProjectRegistryStore::for_root(state_root_dir.to_path_buf()).load() {
        for entry in reg.entries {
            if entry.path.exists() {
                candidates.push((entry.path, entry.name));
            }
        }
    }
    for ws in extra_workspaces {
        if ws.exists() {
            candidates.push((ws.clone(), None));
        }
    }

    let mut visited_state_dirs: HashSet<PathBuf> = HashSet::new();
    for (ws_path, reg_name) in candidates {
        let store = Store::for_workspace_in_root(state_root_dir, &ws_path);
        if !visited_state_dirs.insert(store.state_dir()) {
            continue;
        }
        let Ok((meta, _, legacy_sessions, _)) = store.load_metadata_and_active() else {
            continue;
        };
        let ws_label = workspace_display_label(&ws_path, reg_name.as_deref());

        // 2a. Unread / failed automation inbox items
        for inbox in meta
            .automation_inbox
            .iter()
            .filter(|i| !i.archived && i.unread)
        {
            let st_lower = inbox.status.to_ascii_lowercase();
            let urgency = if st_lower.contains("fail") || st_lower.contains("err") {
                TriageUrgency::FailedRun
            } else {
                TriageUrgency::AutomationDelivery
            };
            seen_session_keys.insert((ws_path.clone(), inbox.session_id.clone()));
            items.push(CrossProjectTriageItem {
                urgency,
                workspace_dir: ws_path.clone(),
                workspace_name: ws_label.clone(),
                session_id: inbox.session_id.clone(),
                title: inbox.automation_name.clone(),
                detail: inbox.summary.chars().take(160).collect(),
                updated_at_ms: normalize_ms(inbox.created_at as i64),
                automation_id: Some(inbox.automation_id.clone()),
            });
        }

        // 2b. Session summaries (or legacy inline sessions) with file edits, worktrees, or task errors
        let mut summaries: Vec<_> = meta.session_summaries.values().cloned().collect();
        if summaries.is_empty() && !legacy_sessions.is_empty() {
            summaries = legacy_sessions
                .values()
                .map(crate::desktop_state::SessionSummary::from_session)
                .collect();
        }
        for sum in summaries {
            if sum.archived || seen_session_keys.contains(&(ws_path.clone(), sum.id.clone())) {
                continue;
            }
            let task_err = meta
                .task_states
                .get(&sum.id)
                .and_then(|t| t.error.as_deref())
                .filter(|e| !e.trim().is_empty());
            if let Some(err_msg) = task_err {
                items.push(CrossProjectTriageItem {
                    urgency: TriageUrgency::FailedRun,
                    workspace_dir: ws_path.clone(),
                    workspace_name: ws_label.clone(),
                    session_id: sum.id.clone(),
                    title: sum.title.clone(),
                    detail: err_msg.chars().take(160).collect(),
                    updated_at_ms: normalize_ms(sum.updated_at),
                    automation_id: None,
                });
            } else if sum.has_changes || sum.has_worktree {
                let detail = match sum.worktree_branch.as_deref() {
                    Some(br) if !br.is_empty() => {
                        format!("Worktree branch `{br}` ready for review")
                    }
                    _ => "Modified files ready for diff review".to_string(),
                };
                items.push(CrossProjectTriageItem {
                    urgency: TriageUrgency::ReadyToReview,
                    workspace_dir: ws_path.clone(),
                    workspace_name: ws_label.clone(),
                    session_id: sum.id.clone(),
                    title: sum.title.clone(),
                    detail,
                    updated_at_ms: normalize_ms(sum.updated_at),
                    automation_id: None,
                });
            } else if sum.has_errors {
                items.push(CrossProjectTriageItem {
                    urgency: TriageUrgency::FailedRun,
                    workspace_dir: ws_path.clone(),
                    workspace_name: ws_label.clone(),
                    session_id: sum.id.clone(),
                    title: sum.title.clone(),
                    detail: "Tool execution reported an error".into(),
                    updated_at_ms: normalize_ms(sum.updated_at),
                    automation_id: None,
                });
            }
        }
    }

    items.sort_by(|a, b| {
        a.urgency
            .cmp(&b.urgency)
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.session_id.cmp(&b.session_id))
    });
    items.truncate(cap);
    items
}

pub fn collect_cross_project_triage_inbox(
    extra_workspaces: &[PathBuf],
    live_overlays: &[LiveRunTriageOverlay],
    max_items: usize,
) -> Vec<CrossProjectTriageItem> {
    collect_cross_project_triage_inbox_in_root(
        &state_root(),
        extra_workspaces,
        live_overlays,
        max_items,
    )
}

pub fn localize_triage_detail(detail: &str, chinese: bool) -> String {
    if !chinese {
        return detail.to_string();
    }
    if detail == "Modified files ready for diff review" {
        return "文件改动待审阅".to_string();
    }
    if detail == "Tool execution reported an error" {
        return "工具执行发生错误".to_string();
    }
    if let Some(rest) = detail.strip_prefix("Worktree branch `") {
        if let Some(branch) = rest.strip_suffix("` ready for review") {
            return format!("独立工作树分支 `{branch}` 待审阅");
        }
    }
    detail.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::{AutomationInboxItem, SavedDesktop};
    use crate::task_state::TaskState;
    use cnx_runtime::{Message, Session, ToolCall};
    use serde_json::json;

    #[test]
    fn collects_and_sorts_cross_project_triage_items_strictly_by_urgency() {
        let tmp = tempfile::tempdir().unwrap();
        let state_dir = tmp.path().join("state");
        let repo_a = tmp.path().join("alpha-service");
        let repo_b = tmp.path().join("beta-web");
        std::fs::create_dir_all(&repo_a).unwrap();
        std::fs::create_dir_all(&repo_b).unwrap();

        let reg_store = ProjectRegistryStore::for_root(state_dir.clone());
        let mut reg = reg_store.load().unwrap();
        let canon_a = reg.upsert(repo_a, Some("Alpha Service".into()), None, 100);
        let canon_b = reg.upsert(repo_b, Some("Beta Web".into()), None, 200);
        reg_store.save(&reg).unwrap();

        // Repo A has a session with file changes (`ReadyToReview`) and an unread automation delivery (`AutomationDelivery`).
        let store_a = Store::for_workspace_in_root(&state_dir, &canon_a);
        let mut saved_a = SavedDesktop::default();
        let mut review_sess = Session::new("s-review-1", "Refactor Auth Middleware");
        review_sess.updated_at = 2_000_000;
        let mut edit_msg = Message::assistant("");
        edit_msg.tool_calls = Some(vec![ToolCall {
            id: "tc-1".into(),
            name: "edit_file".into(),
            arguments: json!({"path": "src/auth.rs"}),
        }]);
        review_sess.messages.push(edit_msg);
        saved_a.sessions.insert(review_sess.id.clone(), review_sess);
        saved_a.automation_inbox.push(AutomationInboxItem {
            id: "inb-1".into(),
            automation_id: "auto-1".into(),
            automation_name: "Daily Dependency Audit".into(),
            session_id: "s-auto-1".into(),
            created_at: 3_000,
            status: "completed".into(),
            summary: "0 vulnerabilities found".into(),
            unread: true,
            ..Default::default()
        });
        store_a.save(&saved_a).unwrap();

        // Repo B has a failed session (`FailedRun`).
        let store_b = Store::for_workspace_in_root(&state_dir, &canon_b);
        let mut saved_b = SavedDesktop::default();
        let mut failed_sess = Session::new("s-fail-1", "Migrate Schema");
        failed_sess.updated_at = 4_000_000;
        saved_b.sessions.insert(failed_sess.id.clone(), failed_sess);
        saved_b.task_states.insert(
            "s-fail-1".into(),
            TaskState {
                error: Some("Migration checksum mismatch".into()),
                ..Default::default()
            },
        );
        store_b.save(&saved_b).unwrap();

        // Live overlay on Repo B awaiting tool approval (`PendingDecision` -> must rank #1!).
        let overlays = vec![LiveRunTriageOverlay {
            workspace_dir: canon_b.clone(),
            session_id: "s-live-approval".into(),
            title: "Deploy Staging Config".into(),
            awaiting_approval_or_question: true,
            detail: "Awaiting approval for `bash`".into(),
            error: None,
            updated_at_ms: 1_000_000,
        }];

        let inbox = collect_cross_project_triage_inbox_in_root(
            &state_dir,
            std::slice::from_ref(&canon_a),
            &overlays,
            20,
        );
        assert_eq!(inbox.len(), 4);
        assert_eq!(inbox[0].urgency, TriageUrgency::PendingDecision);
        assert_eq!(inbox[0].session_id, "s-live-approval");
        assert_eq!(inbox[1].urgency, TriageUrgency::ReadyToReview);
        assert_eq!(inbox[1].session_id, "s-review-1");
        assert_eq!(inbox[1].workspace_name, "Alpha Service");
        assert_eq!(inbox[2].urgency, TriageUrgency::FailedRun);
        assert_eq!(inbox[2].session_id, "s-fail-1");
        assert_eq!(inbox[2].workspace_name, "Beta Web");
        assert_eq!(inbox[3].urgency, TriageUrgency::AutomationDelivery);
        assert_eq!(inbox[3].session_id, "s-auto-1");
    }
}
