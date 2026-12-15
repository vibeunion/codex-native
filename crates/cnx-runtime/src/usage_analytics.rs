//! Append-only local JSONL usage analytics (`usage_events.jsonl`) with windowing,
//! prompt-cache efficiency savings calculation, per-model/day/workspace rollups, and CSV export.

use crate::codex_config::default_managed_data_dir;
use crate::compact::model_pricing;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageEventRecord {
    pub timestamp: u64,
    pub session_id: String,
    pub workspace: String,
    pub provider: String,
    pub model: String,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub service_tier: String,
    pub duration_ms: u64,
}

impl Default for UsageEventRecord {
    fn default() -> Self {
        Self {
            timestamp: 0,
            session_id: String::new(),
            workspace: String::new(),
            provider: String::new(),
            model: String::new(),
            input_tokens: 0,
            cached_input_tokens: 0,
            output_tokens: 0,
            cost_usd: 0.0,
            service_tier: String::new(),
            duration_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageRollupBucket {
    pub key: String,
    pub requests: usize,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageAnalyticsSummary {
    pub requests: usize,
    pub total_input_tokens: u64,
    pub total_cached_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cost_usd: f64,
    pub estimated_cache_saved_usd: f64,
    pub cache_hit_ratio_pct: f64,
    pub fast_tier_requests: usize,
    pub avg_duration_ms: u64,
    pub by_day: Vec<UsageRollupBucket>,
    pub by_model: Vec<UsageRollupBucket>,
    pub by_workspace: Vec<UsageRollupBucket>,
}

pub fn default_usage_log_path() -> PathBuf {
    default_managed_data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("usage_events.jsonl")
}

pub fn append_usage_event(path: &Path, record: &UsageEventRecord) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create usage dir {}", parent.display()))?;
    }
    let mut line = serde_json::to_string(record)?;
    line.push('\n');
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("Failed to open usage log {}", path.display()))?;
    file.write_all(line.as_bytes())?;
    Ok(())
}

/// Reads up to `limit` newest usage events in reverse chronological order.
pub fn read_usage_events(path: &Path, limit: usize) -> Vec<UsageEventRecord> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Vec::new();
    }
    let window: u64 = if limit == 0 {
        4 * 1024 * 1024
    } else {
        (limit.saturating_mul(2048)).clamp(256 * 1024, 4 * 1024 * 1024) as u64
    };
    let Ok(mut file) = fs::File::open(path) else {
        return Vec::new();
    };
    let file_len = meta.len();
    let skip_first_partial = file_len > window;
    if skip_first_partial && file.seek(SeekFrom::End(-(window as i64))).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::with_capacity(window.min(file_len) as usize);
    if (&mut file).take(window).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let raw_cow = String::from_utf8_lossy(&buf);
    let slice = if skip_first_partial {
        match raw_cow.find('\n') {
            Some(pos) => &raw_cow[pos + 1..],
            None => "",
        }
    } else {
        &*raw_cow
    };
    let mut items: Vec<UsageEventRecord> = slice
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                None
            } else {
                serde_json::from_str::<UsageEventRecord>(trimmed).ok()
            }
        })
        .collect();
    items.reverse();
    if limit > 0 && items.len() > limit {
        items.truncate(limit);
    }
    items
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn utc_date_from_unix(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn summarize_usage(
    events: &[UsageEventRecord],
    window_days: Option<u64>,
    now_secs: u64,
) -> UsageAnalyticsSummary {
    let cutoff = window_days.map(|days| now_secs.saturating_sub(days.saturating_mul(86_400)));
    let mut summary = UsageAnalyticsSummary::default();
    let mut total_dur: u128 = 0;

    let mut day_map: BTreeMap<String, UsageRollupBucket> = BTreeMap::new();
    let mut model_map: BTreeMap<String, UsageRollupBucket> = BTreeMap::new();
    let mut ws_map: BTreeMap<String, UsageRollupBucket> = BTreeMap::new();

    for ev in events {
        if let Some(min_ts) = cutoff {
            if ev.timestamp < min_ts {
                continue;
            }
        }
        summary.requests += 1;
        summary.total_input_tokens = summary.total_input_tokens.saturating_add(ev.input_tokens);
        summary.total_cached_tokens = summary
            .total_cached_tokens
            .saturating_add(ev.cached_input_tokens);
        summary.total_output_tokens = summary.total_output_tokens.saturating_add(ev.output_tokens);
        summary.total_cost_usd += ev.cost_usd;
        if ev.service_tier.eq_ignore_ascii_case("priority")
            || ev.service_tier.eq_ignore_ascii_case("ultrafast")
        {
            summary.fast_tier_requests += 1;
        }
        total_dur += ev.duration_ms as u128;

        if ev.cached_input_tokens > 0 {
            let pricing = model_pricing(&ev.model);
            // Prompt cache reads are typically discounted ~75% vs standard input price.
            summary.estimated_cache_saved_usd +=
                (ev.cached_input_tokens as f64 / 1_000_000.0) * pricing.input_per_1m * 0.75;
        }

        let day = utc_date_from_unix(ev.timestamp);
        let day_b = day_map
            .entry(day.clone())
            .or_insert_with(|| UsageRollupBucket {
                key: day,
                ..Default::default()
            });
        day_b.requests += 1;
        day_b.input_tokens = day_b.input_tokens.saturating_add(ev.input_tokens);
        day_b.cached_input_tokens = day_b
            .cached_input_tokens
            .saturating_add(ev.cached_input_tokens);
        day_b.output_tokens = day_b.output_tokens.saturating_add(ev.output_tokens);
        day_b.cost_usd += ev.cost_usd;

        let model_key = if ev.model.trim().is_empty() {
            "(unknown)".to_string()
        } else {
            ev.model.clone()
        };
        let model_b = model_map
            .entry(model_key.clone())
            .or_insert_with(|| UsageRollupBucket {
                key: model_key,
                ..Default::default()
            });
        model_b.requests += 1;
        model_b.input_tokens = model_b.input_tokens.saturating_add(ev.input_tokens);
        model_b.cached_input_tokens = model_b
            .cached_input_tokens
            .saturating_add(ev.cached_input_tokens);
        model_b.output_tokens = model_b.output_tokens.saturating_add(ev.output_tokens);
        model_b.cost_usd += ev.cost_usd;

        let ws_key = if ev.workspace.trim().is_empty() {
            "(default)".to_string()
        } else {
            ev.workspace.clone()
        };
        let ws_b = ws_map
            .entry(ws_key.clone())
            .or_insert_with(|| UsageRollupBucket {
                key: ws_key,
                ..Default::default()
            });
        ws_b.requests += 1;
        ws_b.input_tokens = ws_b.input_tokens.saturating_add(ev.input_tokens);
        ws_b.cached_input_tokens = ws_b
            .cached_input_tokens
            .saturating_add(ev.cached_input_tokens);
        ws_b.output_tokens = ws_b.output_tokens.saturating_add(ev.output_tokens);
        ws_b.cost_usd += ev.cost_usd;
    }

    if summary.total_input_tokens > 0 {
        summary.cache_hit_ratio_pct =
            ((summary.total_cached_tokens as f64 / summary.total_input_tokens as f64) * 100.0)
                .clamp(0.0, 100.0);
    }
    if summary.requests > 0 {
        summary.avg_duration_ms = (total_dur / summary.requests as u128) as u64;
    }

    summary.by_day = day_map.into_values().rev().take(14).collect();
    summary.by_model = model_map.into_values().collect();
    summary
        .by_model
        .sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
    summary.by_model.truncate(8);

    summary.by_workspace = ws_map.into_values().collect();
    summary
        .by_workspace
        .sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
    summary.by_workspace.truncate(8);

    summary
}

fn csv_escape(raw: &str) -> String {
    format!("\"{}\"", raw.replace('"', "\"\""))
}

pub fn export_usage_csv(events: &[UsageEventRecord]) -> String {
    let mut out = String::from(
        "timestamp,session_id,workspace,provider,model,input_tokens,cached_input_tokens,output_tokens,cost_usd,service_tier,duration_ms\n",
    );
    for ev in events {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{:.6},{},{}\n",
            ev.timestamp,
            csv_escape(&ev.session_id),
            csv_escape(&ev.workspace),
            csv_escape(&ev.provider),
            csv_escape(&ev.model),
            ev.input_tokens,
            ev.cached_input_tokens,
            ev.output_tokens,
            ev.cost_usd,
            csv_escape(&ev.service_tier),
            ev.duration_ms
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_filters_window_and_calculates_cache_savings() {
        let now = 1_750_000_000u64;
        let events = vec![
            UsageEventRecord {
                timestamp: now - 3600,
                session_id: "s1".into(),
                workspace: "repo-a".into(),
                provider: "openai".into(),
                model: "gpt-4o".into(),
                input_tokens: 100_000,
                cached_input_tokens: 60_000,
                output_tokens: 10_000,
                cost_usd: 0.35,
                service_tier: "priority".into(),
                duration_ms: 1400,
            },
            UsageEventRecord {
                timestamp: now - (40 * 86_400),
                session_id: "s2".into(),
                workspace: "repo-b".into(),
                provider: "openai".into(),
                model: "gpt-4o".into(),
                input_tokens: 50_000,
                cached_input_tokens: 0,
                output_tokens: 5_000,
                cost_usd: 0.20,
                service_tier: "".into(),
                duration_ms: 800,
            },
        ];

        let sum_7d = summarize_usage(&events, Some(7), now);
        assert_eq!(sum_7d.requests, 1);
        assert_eq!(sum_7d.fast_tier_requests, 1);
        assert!((sum_7d.cache_hit_ratio_pct - 60.0).abs() < 0.01);
        assert!(sum_7d.estimated_cache_saved_usd > 0.0);

        let sum_all = summarize_usage(&events, None, now);
        assert_eq!(sum_all.requests, 2);

        let csv = export_usage_csv(&events);
        assert!(csv.contains("cached_input_tokens"));
        assert!(csv.contains("repo-a"));
    }

    #[test]
    fn read_usage_events_reads_tail_window_on_large_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage_events.jsonl");
        let mut f = fs::File::create(&path).unwrap();
        for i in 0..2000u64 {
            let rec = UsageEventRecord {
                timestamp: 1_750_000_000 + i,
                session_id: format!("session-padding-to-exceed-256kb-{i:04}"),
                workspace: "a".repeat(120),
                provider: "openai".into(),
                model: "gpt-4o".into(),
                input_tokens: 10,
                cached_input_tokens: 0,
                output_tokens: 5,
                cost_usd: 0.001,
                service_tier: String::new(),
                duration_ms: 100,
            };
            writeln!(f, "{}", serde_json::to_string(&rec).unwrap()).unwrap();
        }
        let newest = read_usage_events(&path, 5);
        assert_eq!(newest.len(), 5);
        assert_eq!(newest[0].timestamp, 1_750_001_999);
        assert_eq!(newest[4].timestamp, 1_750_001_995);
    }
}
