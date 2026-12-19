//! Commit-SHA-bound `Mark as viewed` ledger, Stacked PR parent/child navigation,
//! low-noise `P0/P1` review presets, and bounded N-round CI autofix state machine.

use super::prs::GhPrSummary;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Tracks which files in a pull request have been marked viewed at a specific `head_sha`.
/// When new commits update `head_sha`, previously viewed files automatically become unread.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrViewedLedger {
    /// Maps `"<pr_number>:<file_path>"` -> `viewed_head_sha`.
    pub entries: HashMap<String, String>,
}

impl PrViewedLedger {
    fn key(pr_number: u64, file_path: &str) -> String {
        format!("{pr_number}:{}", file_path.trim())
    }

    pub fn mark_viewed(&mut self, pr_number: u64, file_path: &str, head_sha: &str) {
        let sha = head_sha.trim();
        if !sha.is_empty() {
            self.entries
                .insert(Self::key(pr_number, file_path), sha.to_string());
        }
    }

    pub fn unmark_viewed(&mut self, pr_number: u64, file_path: &str) {
        self.entries.remove(&Self::key(pr_number, file_path));
    }

    pub fn toggle_viewed(&mut self, pr_number: u64, file_path: &str, head_sha: &str) -> bool {
        if self.is_viewed_at(pr_number, file_path, head_sha) {
            self.unmark_viewed(pr_number, file_path);
            false
        } else {
            self.mark_viewed(pr_number, file_path, head_sha);
            true
        }
    }

    pub fn is_viewed_at(&self, pr_number: u64, file_path: &str, current_head_sha: &str) -> bool {
        let sha = current_head_sha.trim();
        !sha.is_empty()
            && self
                .entries
                .get(&Self::key(pr_number, file_path))
                .is_some_and(|saved| saved == sha)
    }

    pub fn viewed_count_for_pr(
        &self,
        pr_number: u64,
        files: &[String],
        current_head_sha: &str,
    ) -> usize {
        files
            .iter()
            .filter(|f| self.is_viewed_at(pr_number, f, current_head_sha))
            .count()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackedPrNeighbors {
    pub parent_prs: Vec<u64>,
    pub child_prs: Vec<u64>,
}

/// Resolves direct upstream parent PRs and downstream dependent child PRs for a stacked PR.
pub fn resolve_stacked_pr_neighbors(prs: &[GhPrSummary], current_pr: u64) -> StackedPrNeighbors {
    let Some(cur) = prs.iter().find(|p| p.number == current_pr) else {
        return StackedPrNeighbors::default();
    };
    let parent_prs = prs
        .iter()
        .filter(|p| p.number != current_pr && !p.head_ref.is_empty() && p.head_ref == cur.base_ref)
        .map(|p| p.number)
        .collect();
    let child_prs = prs
        .iter()
        .filter(|p| {
            p.number != current_pr && !cur.head_ref.is_empty() && p.base_ref == cur.head_ref
        })
        .map(|p| p.number)
        .collect();
    StackedPrNeighbors {
        parent_prs,
        child_prs,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewNoisePreset {
    #[default]
    BlockerP0P1Only,
    SecurityFocus,
    ComprehensiveAll,
}

impl ReviewNoisePreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BlockerP0P1Only => "p0_p1_only",
            Self::SecurityFocus => "security_focus",
            Self::ComprehensiveAll => "comprehensive_all",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::BlockerP0P1Only => Self::SecurityFocus,
            Self::SecurityFocus => Self::ComprehensiveAll,
            Self::ComprehensiveAll => Self::BlockerP0P1Only,
        }
    }

    pub fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::BlockerP0P1Only, true) => "低噪 P0/P1 阻断项",
            (Self::BlockerP0P1Only, false) => "Low-Noise P0/P1",
            (Self::SecurityFocus, true) => "安全漏洞专项",
            (Self::SecurityFocus, false) => "Security Focus",
            (Self::ComprehensiveAll, true) => "全量审查",
            (Self::ComprehensiveAll, false) => "Comprehensive",
        }
    }
}

/// Builds a concise prompt directive enforcing the selected pull request review signal-to-noise preset.
pub fn format_pr_review_preset_directive(preset: ReviewNoisePreset) -> &'static str {
    match preset {
        ReviewNoisePreset::BlockerP0P1Only => {
            "Review strictly for P0/P1 release-blocking defects (data corruption, crashes, race conditions, broken contracts, auth/sandbox escapes). Omit style nits and minor naming suggestions; if zero P0/P1 issues exist, approve cleanly."
        }
        ReviewNoisePreset::SecurityFocus => {
            "Audit strictly for security vulnerabilities (command/SQL/prompt injection, path traversal, symlink escape, secret exposure, privilege escalation, unsafe deserialization) with concrete exploit paths and fixes."
        }
        ReviewNoisePreset::ComprehensiveAll => {
            "Provide a structured review prioritized into P0/P1 correctness blockers, P2 maintainability/performance issues, and concrete test coverage gaps."
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiAutofixPhase {
    Idle,
    FixingAndPushing,
    PollingChecks,
    ConvergedGreen,
    HaltedSameError,
    HaltedMaxRounds,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiAutofixLoopState {
    pub workflow_run_id: u64,
    pub max_rounds: u8,
    pub current_round: u8,
    pub phase: CiAutofixPhase,
    pub last_error_fingerprint: Option<String>,
}

impl CiAutofixLoopState {
    pub fn start(workflow_run_id: u64, max_rounds: u8, initial_error_log: &str) -> Self {
        Self {
            workflow_run_id,
            max_rounds: max_rounds.clamp(1, 5),
            current_round: 1,
            phase: CiAutofixPhase::FixingAndPushing,
            last_error_fingerprint: Some(fingerprint_ci_log(initial_error_log)),
        }
    }

    pub fn mark_pushed_waiting_checks(&mut self) {
        if self.phase == CiAutofixPhase::FixingAndPushing {
            self.phase = CiAutofixPhase::PollingChecks;
        }
    }

    /// Advances the bounded CI self-healing state machine upon receiving the latest check outcome.
    pub fn advance_on_check_result(&mut self, checks_passed: bool, latest_error_log: &str) {
        if checks_passed {
            self.phase = CiAutofixPhase::ConvergedGreen;
            return;
        }
        let next_fp = fingerprint_ci_log(latest_error_log);
        if self
            .last_error_fingerprint
            .as_deref()
            .is_some_and(|prev| !prev.is_empty() && prev == next_fp)
        {
            self.phase = CiAutofixPhase::HaltedSameError;
            return;
        }
        if self.current_round >= self.max_rounds {
            self.phase = CiAutofixPhase::HaltedMaxRounds;
            return;
        }
        self.current_round += 1;
        self.last_error_fingerprint = Some(next_fp);
        self.phase = CiAutofixPhase::FixingAndPushing;
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self.phase,
            CiAutofixPhase::ConvergedGreen
                | CiAutofixPhase::HaltedSameError
                | CiAutofixPhase::HaltedMaxRounds
        )
    }
}

fn fingerprint_ci_log(raw: &str) -> String {
    let normalized: String = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|line| {
            // Strip leading ISO timestamps so identical errors across runs match cleanly.
            if line.len() > 24 && line.as_bytes().get(4) == Some(&b'-') && line.contains('Z') {
                line.split_once('Z')
                    .map(|(_, rest)| rest.trim())
                    .unwrap_or(line)
            } else {
                line
            }
        })
        .take(24)
        .collect::<Vec<_>>()
        .join("\n");
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_bound_viewed_ledger_invalidates_on_new_head_sha() {
        let mut ledger = PrViewedLedger::default();
        assert!(ledger.toggle_viewed(42, "src/lib.rs", "sha-aaa"));
        assert!(ledger.is_viewed_at(42, "src/lib.rs", "sha-aaa"));
        // New commit pushed -> automatically unread!
        assert!(!ledger.is_viewed_at(42, "src/lib.rs", "sha-bbb"));
    }

    #[test]
    fn resolves_stacked_pr_neighbors_and_halts_ci_autofix_on_repeat_or_cap() {
        let mk = |number: u64, head: &str, base: &str| GhPrSummary {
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
        let prs = vec![
            mk(101, "feat/part-1", "main"),
            mk(102, "feat/part-2", "feat/part-1"),
            mk(103, "feat/part-3", "feat/part-2"),
        ];
        let nav = resolve_stacked_pr_neighbors(&prs, 102);
        assert_eq!(nav.parent_prs, vec![101]);
        assert_eq!(nav.child_prs, vec![103]);

        // Bounded CI autofix loop halts immediately if error fingerprint repeats
        let mut loop_same =
            CiAutofixLoopState::start(9001, 3, "2026-12-19T00:01:02Z error[E0308]: type mismatch");
        loop_same.mark_pushed_waiting_checks();
        loop_same
            .advance_on_check_result(false, "2026-12-19T00:05:44Z error[E0308]: type mismatch");
        assert_eq!(loop_same.phase, CiAutofixPhase::HaltedSameError);
        assert!(loop_same.is_terminal());

        // Advances on new error and converges when green
        let mut loop_ok = CiAutofixLoopState::start(9002, 3, "error: missing import");
        loop_ok.mark_pushed_waiting_checks();
        loop_ok.advance_on_check_result(false, "error: clippy::unused_unit");
        assert_eq!(loop_ok.current_round, 2);
        assert_eq!(loop_ok.phase, CiAutofixPhase::FixingAndPushing);
        loop_ok.mark_pushed_waiting_checks();
        loop_ok.advance_on_check_result(true, "");
        assert_eq!(loop_ok.phase, CiAutofixPhase::ConvergedGreen);
    }
}
