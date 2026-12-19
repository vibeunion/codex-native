//! Resilient diff cache, PR label delta computation, and notification quiet-hour rules.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Keeps the last known good diff snapshot visible when a refresh fails.
#[derive(Debug, Clone)]
pub struct ResilientDiffCache<T> {
    last_good: Option<T>,
    last_error: Option<String>,
    stale: bool,
}

impl<T> Default for ResilientDiffCache<T> {
    fn default() -> Self {
        Self {
            last_good: None,
            last_error: None,
            stale: false,
        }
    }
}

impl<T> ResilientDiffCache<T> {
    pub fn update_ok(&mut self, value: T) {
        self.last_good = Some(value);
        self.last_error = None;
        self.stale = false;
    }

    pub fn record_error(&mut self, err: impl Into<String>) {
        self.last_error = Some(err.into());
        if self.last_good.is_some() {
            self.stale = true;
        }
    }

    pub fn value(&self) -> Option<&T> {
        self.last_good.as_ref()
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
}

/// Computes `(labels_to_add, labels_to_remove)` between current and desired label sets.
pub fn compute_label_delta(current: &[String], desired: &[String]) -> (Vec<String>, Vec<String>) {
    let cur: BTreeSet<&str> = current
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let des: BTreeSet<&str> = desired
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let to_add = des.difference(&cur).map(|s| (*s).to_string()).collect();
    let to_remove = cur.difference(&des).map(|s| (*s).to_string()).collect();
    (to_add, to_remove)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationQuietRule {
    pub enabled: bool,
    pub quiet_start_hour: u8,
    pub quiet_end_hour: u8,
    pub allow_urgent_bypass: bool,
    pub muted_thread_ids: BTreeSet<String>,
}

impl Default for NotificationQuietRule {
    fn default() -> Self {
        Self {
            enabled: false,
            quiet_start_hour: 22,
            quiet_end_hour: 8,
            allow_urgent_bypass: true,
            muted_thread_ids: BTreeSet::new(),
        }
    }
}

impl NotificationQuietRule {
    pub fn is_quiet_hour(&self, hour_24: u8) -> bool {
        if !self.enabled {
            return false;
        }
        let h = hour_24 % 24;
        let s = self.quiet_start_hour % 24;
        let e = self.quiet_end_hour % 24;
        if s == e {
            return false;
        }
        if s < e {
            h >= s && h < e
        } else {
            h >= s || h < e
        }
    }

    pub fn should_notify(&self, thread_id: &str, hour_24: u8, is_urgent: bool) -> bool {
        if self.muted_thread_ids.contains(thread_id) {
            return false;
        }
        if is_urgent && self.allow_urgent_bypass {
            return true;
        }
        !self.is_quiet_hour(hour_24)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_last_good_diff_on_refresh_failure() {
        let mut cache = ResilientDiffCache::default();
        cache.update_ok("diff --git a/x b/x");
        cache.record_error("network timeout");
        assert_eq!(cache.value(), Some(&"diff --git a/x b/x"));
        assert!(cache.is_stale());
        assert_eq!(cache.last_error(), Some("network timeout"));
    }

    #[test]
    fn computes_pr_label_delta() {
        let cur = vec!["bug".into(), "wip".into()];
        let des = vec!["bug".into(), "ready".into()];
        let (add, rem) = compute_label_delta(&cur, &des);
        assert_eq!(add, vec!["ready".to_string()]);
        assert_eq!(rem, vec!["wip".to_string()]);
    }

    #[test]
    fn respects_overnight_quiet_hours_and_urgent_bypass() {
        let mut rule = NotificationQuietRule {
            enabled: true,
            quiet_start_hour: 22,
            quiet_end_hour: 8,
            allow_urgent_bypass: true,
            muted_thread_ids: BTreeSet::new(),
        };
        assert!(!rule.should_notify("t-1", 23, false));
        assert!(rule.should_notify("t-1", 23, true));
        assert!(rule.should_notify("t-1", 10, false));
        rule.muted_thread_ids.insert("t-1".into());
        assert!(!rule.should_notify("t-1", 10, true));
    }
}
