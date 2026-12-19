//! Activity feed grouping by latest update recency and scheduled-task filtering.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ActivityTimeBucket {
    LastHour,
    Today,
    ThisWeek,
    Earlier,
}

impl ActivityTimeBucket {
    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::LastHour => ("最近 1 小时", "Last Hour"),
            Self::Today => ("今天", "Today"),
            Self::ThisWeek => ("本周", "This Week"),
            Self::Earlier => ("更早", "Earlier"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityFeedItem {
    pub id: String,
    pub title: String,
    pub updated_at_secs: i64,
    pub is_scheduled: bool,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityGroup {
    pub bucket: ActivityTimeBucket,
    pub items: Vec<ActivityFeedItem>,
}

/// Assigns a timestamp delta into a stable recency bucket.
pub const fn bucket_for_age(now_secs: i64, updated_at_secs: i64) -> ActivityTimeBucket {
    let raw = now_secs.saturating_sub(updated_at_secs);
    let age = if raw < 0 { 0 } else { raw };
    if age < 3_600 {
        ActivityTimeBucket::LastHour
    } else if age < 86_400 {
        ActivityTimeBucket::Today
    } else if age < 7 * 86_400 {
        ActivityTimeBucket::ThisWeek
    } else {
        ActivityTimeBucket::Earlier
    }
}

/// Filters optional scheduled items and groups remaining entries newest-first by recency bucket.
pub fn group_activity_feed(
    items: &[ActivityFeedItem],
    now_secs: i64,
    hide_scheduled: bool,
) -> Vec<ActivityGroup> {
    let mut filtered: Vec<ActivityFeedItem> = items
        .iter()
        .filter(|it| !hide_scheduled || !it.is_scheduled)
        .cloned()
        .collect();
    filtered.sort_by(|a, b| b.updated_at_secs.cmp(&a.updated_at_secs));

    let order = [
        ActivityTimeBucket::LastHour,
        ActivityTimeBucket::Today,
        ActivityTimeBucket::ThisWeek,
        ActivityTimeBucket::Earlier,
    ];
    let mut groups = Vec::new();
    for bucket in order {
        let bucket_items: Vec<ActivityFeedItem> = filtered
            .iter()
            .filter(|it| bucket_for_age(now_secs, it.updated_at_secs) == bucket)
            .cloned()
            .collect();
        if !bucket_items.is_empty() {
            groups.push(ActivityGroup {
                bucket,
                items: bucket_items,
            });
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_recency_and_filters_scheduled_tasks() {
        let now = 1_000_000;
        let items = vec![
            ActivityFeedItem {
                id: "a".into(),
                title: "Active chat".into(),
                updated_at_secs: now - 120,
                is_scheduled: false,
                status: "running".into(),
            },
            ActivityFeedItem {
                id: "b".into(),
                title: "Nightly audit".into(),
                updated_at_secs: now - 300,
                is_scheduled: true,
                status: "done".into(),
            },
            ActivityFeedItem {
                id: "c".into(),
                title: "Older task".into(),
                updated_at_secs: now - 10 * 86_400,
                is_scheduled: false,
                status: "done".into(),
            },
        ];

        let with_sched = group_activity_feed(&items, now, false);
        assert_eq!(with_sched.len(), 2);
        assert_eq!(with_sched[0].bucket, ActivityTimeBucket::LastHour);
        assert_eq!(with_sched[0].items.len(), 2);

        let hidden = group_activity_feed(&items, now, true);
        assert_eq!(hidden.len(), 2);
        assert_eq!(hidden[0].items.len(), 1);
        assert_eq!(hidden[0].items[0].id, "a");
        assert_eq!(hidden[1].bucket, ActivityTimeBucket::Earlier);
    }
}
