//! Pure leaf model for shell-owned data-only UI extension slots (27-icon whitelist,
//! unread badge caps, stopped-host reload action) and 5-state remote connection continuity.

use serde::{Deserialize, Serialize};

/// Shell-owned 27-icon whitelist for data-only extension slots; unknown icons fall back to `"puzzle"`.
pub const ALLOWED_EXTENSION_ICONS: [&str; 27] = [
    "activity",
    "bell",
    "bot",
    "chart-bar",
    "chart-pie",
    "check-circle",
    "clock",
    "cpu",
    "database",
    "eye",
    "file-text",
    "gauge",
    "git-branch",
    "git-merge",
    "git-pull-request",
    "globe",
    "info",
    "layers",
    "list",
    "log-in",
    "log-out",
    "message-square",
    "puzzle",
    "sparkles",
    "terminal",
    "timer",
    "zap",
];

pub fn sanitize_extension_icon(raw: &str) -> &'static str {
    let normalized = raw.trim().to_ascii_lowercase();
    for &allowed in &ALLOWED_EXTENSION_ICONS {
        if allowed == normalized {
            return allowed;
        }
    }
    "puzzle"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionSlotSurface {
    ComposerStatus,
    NavPrimary,
    #[allow(dead_code)]
    SidePaneLauncher,
    ComposerMention,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionHostLifecycle {
    #[default]
    Running,
    Stopped,
    #[allow(dead_code)]
    Faulted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionUnreadBadge {
    #[default]
    None,
    Dot,
    #[allow(dead_code)]
    Count(u32),
}

impl ExtensionUnreadBadge {
    pub fn format_label(self) -> Option<String> {
        match self {
            Self::None | Self::Count(0) => None,
            Self::Dot => Some("•".into()),
            Self::Count(n) if n > 99 => Some("99+".into()),
            Self::Count(n) => Some(n.to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionSlotDescriptor {
    pub extension_id: String,
    pub slot: ExtensionSlotSurface,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    pub icon_name: String,
    #[serde(default)]
    pub status_pill_text: Option<String>,
    #[serde(default)]
    pub mention_trigger: Option<String>,
    #[serde(default)]
    pub badge: ExtensionUnreadBadge,
    #[serde(default)]
    pub lifecycle: ExtensionHostLifecycle,
}

impl ExtensionSlotDescriptor {
    pub fn resolved_icon(&self) -> &'static str {
        sanitize_extension_icon(&self.icon_name)
    }

    pub const fn needs_reload_action(&self) -> bool {
        matches!(
            self.lifecycle,
            ExtensionHostLifecycle::Stopped | ExtensionHostLifecycle::Faulted
        )
    }
}

/// Five-state semantic connection status decoupled from transport label (`SSH`, `WSL`, `Docker`, `LAN`, `Relay`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticConnectionHealth {
    Connected,
    Connecting,
    SyncingProgress,
    DegradedWarning,
    Disconnected,
}

impl SemanticConnectionHealth {
    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Connected => ("已连接", "Connected"),
            Self::Connecting => ("连接握手中", "Connecting"),
            Self::SyncingProgress => ("进度同步中", "Syncing"),
            Self::DegradedWarning => ("受限 / 需处理", "Attention"),
            Self::Disconnected => ("未连接", "Offline"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContinuityComparisonModel {
    pub session_id: String,
    pub session_title: String,
    pub local_message_count: usize,
    pub remote_message_count: usize,
    pub missed_messages_delta: usize,
    pub remote_running: bool,
    pub remote_pending_approvals: usize,
    pub remote_pending_questions: usize,
    pub latest_seq: u64,
    pub paired_device_count: usize,
}

#[allow(clippy::too_many_arguments)]
pub fn build_continuity_comparison(
    session_id: &str,
    session_title: &str,
    local_message_count: usize,
    remote_message_count: usize,
    remote_running: bool,
    remote_pending_approvals: usize,
    remote_pending_questions: usize,
    latest_seq: u64,
    paired_device_count: usize,
) -> Option<ContinuityComparisonModel> {
    if session_id.trim().is_empty() {
        return None;
    }
    let missed_messages_delta = remote_message_count.saturating_sub(local_message_count);
    let has_live_remote_state = paired_device_count > 0
        || missed_messages_delta > 0
        || remote_running
        || remote_pending_approvals > 0
        || remote_pending_questions > 0;
    if !has_live_remote_state {
        return None;
    }
    Some(ContinuityComparisonModel {
        session_id: session_id.to_string(),
        session_title: if session_title.trim().is_empty() {
            "Active Thread".into()
        } else {
            session_title.trim().to_string()
        },
        local_message_count,
        remote_message_count,
        missed_messages_delta,
        remote_running,
        remote_pending_approvals,
        remote_pending_questions,
        latest_seq,
        paired_device_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_27_icon_whitelist_with_puzzle_fallback_and_unread_caps() {
        assert_eq!(ALLOWED_EXTENSION_ICONS.len(), 27);
        assert_eq!(sanitize_extension_icon("git-pull-request"), "git-pull-request");
        assert_eq!(sanitize_extension_icon("  SPARKLES "), "sparkles");
        assert_eq!(sanitize_extension_icon("arbitrary-custom-svg"), "puzzle");
        assert_eq!(sanitize_extension_icon(""), "puzzle");

        assert_eq!(ExtensionUnreadBadge::None.format_label(), None);
        assert_eq!(ExtensionUnreadBadge::Count(0).format_label(), None);
        assert_eq!(
            ExtensionUnreadBadge::Dot.format_label().as_deref(),
            Some("•")
        );
        assert_eq!(
            ExtensionUnreadBadge::Count(42).format_label().as_deref(),
            Some("42")
        );
        assert_eq!(
            ExtensionUnreadBadge::Count(100).format_label().as_deref(),
            Some("99+")
        );
    }

    #[test]
    fn stopped_or_faulted_extension_exposes_reload_and_continuity_detects_remote_delta() {
        let mut slot = ExtensionSlotDescriptor {
            extension_id: "ext.ci-monitor".into(),
            slot: ExtensionSlotSurface::ComposerStatus,
            title: "CI Monitor".into(),
            subtitle: Some("3 checks".into()),
            icon_name: "unknown-icon".into(),
            status_pill_text: Some("CI 3/3".into()),
            mention_trigger: Some("ci".into()),
            badge: ExtensionUnreadBadge::Count(128),
            lifecycle: ExtensionHostLifecycle::Stopped,
        };
        assert_eq!(slot.resolved_icon(), "puzzle");
        assert!(slot.needs_reload_action());
        slot.lifecycle = ExtensionHostLifecycle::Running;
        assert!(!slot.needs_reload_action());

        let cmp = build_continuity_comparison(
            "sess-9",
            "Refactor Auth",
            6,
            10,
            true,
            1,
            0,
            24,
            1,
        )
        .expect("should build continuity comparison");
        assert_eq!(cmp.missed_messages_delta, 4);
        assert!(cmp.remote_running);
        assert_eq!(cmp.remote_pending_approvals, 1);
        assert_eq!(cmp.latest_seq, 24);
    }
}
