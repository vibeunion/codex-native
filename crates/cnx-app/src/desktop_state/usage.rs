use super::now;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UsageLedgerEntry {
    pub date: String,
    pub project: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
}

impl Default for UsageLedgerEntry {
    fn default() -> Self {
        Self {
            date: String::new(),
            project: String::new(),
            model: String::new(),
            input_tokens: 0,
            output_tokens: 0,
            cost_usd: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageBucketSummary {
    pub label: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
}

pub fn today_utc_date() -> String {
    let days = (now() / 86_400) as i64;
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

pub fn record_usage_entry(
    ledger: &mut Vec<UsageLedgerEntry>,
    project: &str,
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cost_usd: f64,
) {
    if input_tokens == 0 && output_tokens == 0 {
        return;
    }
    let date = today_utc_date();
    if let Some(existing) = ledger
        .iter_mut()
        .find(|e| e.date == date && e.project == project && e.model == model)
    {
        existing.input_tokens = existing.input_tokens.saturating_add(input_tokens);
        existing.output_tokens = existing.output_tokens.saturating_add(output_tokens);
        existing.cost_usd += cost_usd;
        return;
    }
    ledger.push(UsageLedgerEntry {
        date,
        project: project.to_string(),
        model: model.to_string(),
        input_tokens,
        output_tokens,
        cost_usd,
    });
    if ledger.len() > 500 {
        let excess = ledger.len() - 500;
        ledger.drain(..excess);
    }
}

fn summarize_usage_by(
    ledger: &[UsageLedgerEntry],
    key_fn: fn(&UsageLedgerEntry) -> &str,
) -> Vec<UsageBucketSummary> {
    let mut map: std::collections::BTreeMap<String, UsageBucketSummary> =
        std::collections::BTreeMap::new();
    for entry in ledger {
        let k = key_fn(entry).to_string();
        let slot = map.entry(k.clone()).or_insert_with(|| UsageBucketSummary {
            label: k,
            ..Default::default()
        });
        slot.input_tokens = slot.input_tokens.saturating_add(entry.input_tokens);
        slot.output_tokens = slot.output_tokens.saturating_add(entry.output_tokens);
        slot.cost_usd += entry.cost_usd;
    }
    let mut rows: Vec<UsageBucketSummary> = map.into_values().collect();
    rows.sort_by(|a, b| {
        b.cost_usd
            .partial_cmp(&a.cost_usd)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.label.cmp(&a.label))
    });
    rows
}

pub fn summarize_usage_by_day(ledger: &[UsageLedgerEntry]) -> Vec<UsageBucketSummary> {
    let mut rows = summarize_usage_by(ledger, |e| e.date.as_str());
    rows.sort_by(|a, b| b.label.cmp(&a.label));
    rows
}

pub fn summarize_usage_by_model(ledger: &[UsageLedgerEntry]) -> Vec<UsageBucketSummary> {
    summarize_usage_by(ledger, |e| e.model.as_str())
}

pub fn summarize_usage_by_project(ledger: &[UsageLedgerEntry]) -> Vec<UsageBucketSummary> {
    summarize_usage_by(ledger, |e| e.project.as_str())
}
