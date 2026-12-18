use std::collections::{BTreeMap, BTreeSet};

/// Pure-Rust Usage Stats aggregation & chart geometry model for `Settings -> Usage`.
///
/// `settings-usage-stats.md` invariants:
/// - `ESTIMATED_TOKEN_CHAR_DIVISOR = 3` fallback when explicit token telemetry is 0.
/// - 52-week Sunday-first (`7 x 52`) activity heatmap with `Daily` / `Weekly` / `Cumulative`
///   modes and up to the last 12 month labels anchored on the week containing day `1`.
/// - 7d / 30d continuous zero-filled daily trend series scaled against single-series peak Y
///   (never stacked sum) + width-aware X-axis date tick skipping.
/// - `<= 6` model donut slices (top 5 + `"Other"` tail when > 6 models exist).
pub const ESTIMATED_TOKEN_CHAR_DIVISOR: usize = 3;
pub const HEATMAP_WEEKS: usize = 52;
pub const HEATMAP_DAYS_PER_WEEK: usize = 7;
pub const MAX_DONUT_SLICES: usize = 6;
pub const MAX_TREND_SERIES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum UsageActivityMode {
    #[default]
    Daily,
    Weekly,
    Cumulative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum UsageTrendRange {
    Days7,
    #[default]
    Days30,
}

impl UsageTrendRange {
    pub fn days(self) -> usize {
        match self {
            Self::Days7 => 7,
            Self::Days30 => 30,
        }
    }
}

#[derive(Clone, Debug)]
pub struct UsageSessionSample {
    pub timestamp_ms: i64,
    pub model: String,
    pub explicit_tokens: u64,
    pub fallback_chars: usize,
    pub message_count: usize,
}

impl UsageSessionSample {
    pub fn effective_tokens(&self) -> u64 {
        if self.explicit_tokens > 0 {
            self.explicit_tokens
        } else if self.fallback_chars > 0 {
            ((self.fallback_chars + ESTIMATED_TOKEN_CHAR_DIVISOR - 1)
                / ESTIMATED_TOKEN_CHAR_DIVISOR) as u64
        } else {
            0
        }
    }

    pub fn normalized_model(&self) -> String {
        let trimmed = self.model.trim();
        if trimmed.is_empty() {
            "unknown".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsageKpiSummary {
    #[allow(dead_code)]
    pub total_tokens: u64,
    pub total_sessions: usize,
    pub active_days: usize,
    pub top_model: Option<String>,
    pub top_model_tokens: u64,
    pub longest_session_tokens: u64,
    pub longest_session_messages: usize,
    pub current_streak_days: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeatmapCell {
    pub week_idx: usize,
    pub dow_sunday_first: usize,
    pub unix_day: i64,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub daily_tokens: u64,
    pub weekly_tokens: u64,
    pub cumulative_tokens: u64,
    pub is_future: bool,
}

impl HeatmapCell {
    pub fn value_for_mode(&self, mode: UsageActivityMode) -> u64 {
        if self.is_future {
            return 0;
        }
        match mode {
            UsageActivityMode::Daily => self.daily_tokens,
            UsageActivityMode::Weekly => self.weekly_tokens,
            UsageActivityMode::Cumulative => self.cumulative_tokens,
        }
    }

    pub fn iso_date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    #[allow(dead_code)]
    pub fn short_month_day(&self) -> String {
        format!("{:02}/{:02}", self.month, self.day)
    }
}

#[derive(Clone, Debug)]
pub struct UsageHeatmapGrid {
    /// Indexed as `[week_idx][dow_sunday_first]` (`52 x 7`).
    pub columns: Vec<[HeatmapCell; HEATMAP_DAYS_PER_WEEK]>,
    /// `(week_idx, month_1_to_12)` anchored on the week containing day `1`, capped to last 12.
    pub month_anchors: Vec<(usize, u32)>,
    pub max_daily_tokens: u64,
    pub max_weekly_tokens: u64,
    pub max_cumulative_tokens: u64,
}

impl UsageHeatmapGrid {
    pub fn intensity_level(&self, cell: &HeatmapCell, mode: UsageActivityMode) -> u8 {
        if cell.is_future {
            return 0;
        }
        let val = cell.value_for_mode(mode);
        if val == 0 {
            return 0;
        }
        let max_val = match mode {
            UsageActivityMode::Daily => self.max_daily_tokens,
            UsageActivityMode::Weekly => self.max_weekly_tokens,
            UsageActivityMode::Cumulative => self.max_cumulative_tokens,
        };
        if max_val == 0 {
            return 0;
        }
        let ratio = (val as f64) / (max_val as f64);
        if ratio <= 0.20 {
            1
        } else if ratio <= 0.48 {
            2
        } else if ratio <= 0.76 {
            3
        } else {
            4
        }
    }

    pub fn week_range_dates(&self, week_idx: usize) -> Option<(String, String)> {
        let col = self.columns.get(week_idx)?;
        let start = col[0].iso_date();
        let end = col
            .iter()
            .rev()
            .find(|c| !c.is_future)
            .unwrap_or(&col[HEATMAP_DAYS_PER_WEEK - 1])
            .iso_date();
        Some((start, end))
    }
}

#[derive(Clone, Debug)]
pub struct UsageTrendSeries {
    pub label: String,
    pub palette_idx: usize,
    pub daily_values: Vec<u64>,
    #[allow(dead_code)]
    pub total_tokens: u64,
}

#[derive(Clone, Debug)]
pub struct UsageTrendChartData {
    #[allow(dead_code)]
    pub range: UsageTrendRange,
    pub day_labels: Vec<String>,
    pub iso_dates: Vec<String>,
    pub daily_totals: Vec<u64>,
    pub series: Vec<UsageTrendSeries>,
    /// Single-series peak across individual model curves (never stacked sum).
    pub single_series_peak_y: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UsageModelSlice {
    pub label: String,
    pub tokens: u64,
    pub share_ratio: f32,
    pub palette_idx: usize,
    pub is_other_tail: bool,
}

#[derive(Clone, Debug)]
pub struct UsageStatsSnapshot {
    pub kpis: UsageKpiSummary,
    pub heatmap: UsageHeatmapGrid,
    pub trend_7d: UsageTrendChartData,
    pub trend_30d: UsageTrendChartData,
    pub donut_slices: Vec<UsageModelSlice>,
}

/// Converts a Unix day index (`days since 1970-01-01 UTC`) to `(year, month, day)`.
pub fn civil_from_unix_day(unix_day: i64) -> (i32, u32, u32) {
    let z = unix_day + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m, d)
}

/// Sunday-first weekday (`0 = Sunday`, `1 = Monday`, ..., `6 = Saturday`).
/// `1970-01-01` was Thursday (`4`).
pub fn sunday_first_dow(unix_day: i64) -> usize {
    (unix_day + 4).rem_euclid(7) as usize
}

pub fn unix_day_from_ms(timestamp_ms: i64, local_offset_secs: i64) -> i64 {
    let secs = timestamp_ms.div_euclid(1_000) + local_offset_secs;
    secs.div_euclid(86_400)
}

/// Splits formatted token volume into `(monospace_numeric_part, ui_sans_unit_part)`
/// so callers render crisp tabular numerals paired with UI Sans units (`DESIGN.md`).
pub fn format_compact_token_parts(tokens: u64, zh: bool) -> (String, &'static str) {
    if zh {
        if tokens >= 100_000_000 {
            (
                trim_trailing_decimal(tokens as f64 / 100_000_000.0),
                "亿 tokens",
            )
        } else if tokens >= 10_000 {
            (trim_trailing_decimal(tokens as f64 / 10_000.0), "万 tokens")
        } else {
            (format_grouped_u64(tokens), "tokens")
        }
    } else if tokens >= 1_000_000_000 {
        (
            format!("{}B", trim_trailing_decimal(tokens as f64 / 1_000_000_000.0)),
            "tokens",
        )
    } else if tokens >= 1_000_000 {
        (
            format!("{}M", trim_trailing_decimal(tokens as f64 / 1_000_000.0)),
            "tokens",
        )
    } else if tokens >= 1_000 {
        (
            format!("{}K", trim_trailing_decimal(tokens as f64 / 1_000.0)),
            "tokens",
        )
    } else {
        (tokens.to_string(), "tokens")
    }
}

pub fn format_compact_axis_number(tokens: u64, zh: bool) -> String {
    if tokens == 0 {
        return "0".to_string();
    }
    if zh {
        if tokens >= 100_000_000 {
            format!("{}亿", trim_trailing_decimal(tokens as f64 / 100_000_000.0))
        } else if tokens >= 10_000 {
            format!("{}万", trim_trailing_decimal(tokens as f64 / 10_000.0))
        } else {
            format_grouped_u64(tokens)
        }
    } else if tokens >= 1_000_000_000 {
        format!("{}B", trim_trailing_decimal(tokens as f64 / 1_000_000_000.0))
    } else if tokens >= 1_000_000 {
        format!("{}M", trim_trailing_decimal(tokens as f64 / 1_000_000.0))
    } else if tokens >= 1_000 {
        format!("{}K", trim_trailing_decimal(tokens as f64 / 1_000.0))
    } else {
        tokens.to_string()
    }
}

fn trim_trailing_decimal(val: f64) -> String {
    let formatted = if val >= 100.0 {
        format!("{val:.0}")
    } else if val >= 10.0 {
        format!("{val:.1}")
    } else {
        format!("{val:.2}")
    };
    if formatted.contains('.') {
        formatted
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    } else {
        formatted
    }
}

pub fn format_grouped_u64(n: u64) -> String {
    let raw = n.to_string();
    let mut out = String::with_capacity(raw.len() + raw.len() / 3);
    for (idx, ch) in raw.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn month_short_label(month: u32, zh: bool) -> &'static str {
    if zh {
        match month {
            1 => "1月",
            2 => "2月",
            3 => "3月",
            4 => "4月",
            5 => "5月",
            6 => "6月",
            7 => "7月",
            8 => "8月",
            9 => "9月",
            10 => "10月",
            11 => "11月",
            12 => "12月",
            _ => "",
        }
    } else {
        match month {
            1 => "Jan",
            2 => "Feb",
            3 => "Mar",
            4 => "Apr",
            5 => "May",
            6 => "Jun",
            7 => "Jul",
            8 => "Aug",
            9 => "Sep",
            10 => "Oct",
            11 => "Nov",
            12 => "Dec",
            _ => "",
        }
    }
}

/// Computes non-overlapping X-axis tick indices based on available plot width,
/// always preserving the first and last dates (`settings-usage-stats.md`).
pub fn select_x_tick_indices(total_days: usize, available_width_px: f32) -> Vec<usize> {
    if total_days == 0 {
        return Vec::new();
    }
    if total_days == 1 {
        return vec![0];
    }
    let min_label_slot_px = 54.0_f32;
    let max_ticks = ((available_width_px.max(120.0) / min_label_slot_px).floor() as usize).max(2);
    if total_days <= max_ticks {
        return (0..total_days).collect();
    }
    let stride = ((total_days - 1) + (max_ticks - 2)) / (max_ticks - 1);
    let stride = stride.max(1);
    let mut ticks = Vec::new();
    let mut idx = 0;
    while idx < total_days - 1 {
        ticks.push(idx);
        idx += stride;
    }
    if let Some(&last_pushed) = ticks.last() {
        if last_pushed != total_days - 1 {
            if (total_days - 1) - last_pushed < (stride / 2).max(1) && ticks.len() > 1 {
                ticks.pop();
            }
            ticks.push(total_days - 1);
        }
    }
    ticks
}

pub fn build_usage_stats_snapshot(
    samples: &[UsageSessionSample],
    now_ms: i64,
    local_offset_secs: i64,
    other_label: &str,
) -> UsageStatsSnapshot {
    let today_day = unix_day_from_ms(now_ms, local_offset_secs);

    let mut total_tokens = 0_u64;
    let mut longest_session_tokens = 0_u64;
    let mut longest_session_messages = 0_usize;
    let mut active_day_set = BTreeSet::new();
    let mut daily_totals: BTreeMap<i64, u64> = BTreeMap::new();
    let mut model_totals: BTreeMap<String, u64> = BTreeMap::new();
    let mut daily_by_model: BTreeMap<(i64, String), u64> = BTreeMap::new();

    for sample in samples {
        let tokens = sample.effective_tokens();
        let day = unix_day_from_ms(sample.timestamp_ms, local_offset_secs);
        let model = sample.normalized_model();

        total_tokens = total_tokens.saturating_add(tokens);
        if tokens > longest_session_tokens
            || (tokens == longest_session_tokens
                && sample.message_count > longest_session_messages)
        {
            longest_session_tokens = tokens;
            longest_session_messages = sample.message_count;
        }

        if tokens > 0 || sample.message_count > 0 {
            active_day_set.insert(day);
        }
        *daily_totals.entry(day).or_insert(0) += tokens;
        *model_totals.entry(model.clone()).or_insert(0) += tokens;
        *daily_by_model.entry((day, model)).or_insert(0) += tokens;
    }

    let mut ranked_models: Vec<(String, u64)> = model_totals
        .into_iter()
        .filter(|(_, t)| *t > 0)
        .collect();
    ranked_models.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let (top_model, top_model_tokens) = ranked_models
        .first()
        .map(|(m, t)| (Some(m.clone()), *t))
        .unwrap_or((None, 0));

    // Current consecutive active-day streak (anchored on today, or yesterday if today not yet active).
    let mut current_streak_days = 0_usize;
    let streak_anchor = if active_day_set.contains(&today_day) {
        Some(today_day)
    } else if active_day_set.contains(&(today_day - 1)) {
        Some(today_day - 1)
    } else {
        None
    };
    if let Some(start_day) = streak_anchor {
        let mut cursor = start_day;
        while active_day_set.contains(&cursor) {
            current_streak_days += 1;
            cursor -= 1;
        }
    }

    let kpis = UsageKpiSummary {
        total_tokens,
        total_sessions: samples.len(),
        active_days: active_day_set.len(),
        top_model,
        top_model_tokens,
        longest_session_tokens,
        longest_session_messages,
        current_streak_days,
    };

    let heatmap = build_heatmap_grid(today_day, &daily_totals);
    let donut_slices = build_donut_slices(&ranked_models, total_tokens, other_label);
    let trend_7d = build_trend_chart(
        UsageTrendRange::Days7,
        today_day,
        &ranked_models,
        &daily_totals,
        &daily_by_model,
        other_label,
    );
    let trend_30d = build_trend_chart(
        UsageTrendRange::Days30,
        today_day,
        &ranked_models,
        &daily_totals,
        &daily_by_model,
        other_label,
    );

    UsageStatsSnapshot {
        kpis,
        heatmap,
        trend_7d,
        trend_30d,
        donut_slices,
    }
}

fn build_heatmap_grid(today_day: i64, daily_totals: &BTreeMap<i64, u64>) -> UsageHeatmapGrid {
    let today_dow = sunday_first_dow(today_day) as i64;
    let current_week_sunday = today_day - today_dow;
    let grid_start_sunday = current_week_sunday - ((HEATMAP_WEEKS as i64 - 1) * 7);

    // Seed cumulative counter with all activity prior to `grid_start_sunday`.
    let mut running_cumulative: u64 = daily_totals
        .range(..grid_start_sunday)
        .map(|(_, &v)| v)
        .sum();

    let mut columns = Vec::with_capacity(HEATMAP_WEEKS);
    let mut raw_month_anchors: Vec<(usize, u32)> = Vec::new();
    let mut max_daily_tokens = 0_u64;
    let mut max_weekly_tokens = 0_u64;
    let mut max_cumulative_tokens = 0_u64;

    for week_idx in 0..HEATMAP_WEEKS {
        let week_sunday = grid_start_sunday + (week_idx as i64) * 7;
        let mut week_sum = 0_u64;
        let mut first_of_month_in_week: Option<u32> = None;

        for dow in 0..HEATMAP_DAYS_PER_WEEK {
            let day_idx = week_sunday + (dow as i64);
            let (_, month, day) = civil_from_unix_day(day_idx);
            if day == 1 {
                first_of_month_in_week = Some(month);
            }
            if day_idx <= today_day {
                let d_tokens = daily_totals.get(&day_idx).copied().unwrap_or(0);
                week_sum = week_sum.saturating_add(d_tokens);
            }
        }

        if let Some(month) = first_of_month_in_week {
            raw_month_anchors.push((week_idx, month));
        }

        if week_sum > max_weekly_tokens {
            max_weekly_tokens = week_sum;
        }

        let mut col = [HeatmapCell {
            week_idx,
            dow_sunday_first: 0,
            unix_day: week_sunday,
            year: 1970,
            month: 1,
            day: 1,
            daily_tokens: 0,
            weekly_tokens: week_sum,
            cumulative_tokens: 0,
            is_future: false,
        }; HEATMAP_DAYS_PER_WEEK];

        for (dow, slot) in col.iter_mut().enumerate() {
            let day_idx = week_sunday + (dow as i64);
            let (year, month, day) = civil_from_unix_day(day_idx);
            let is_future = day_idx > today_day;
            let daily = if is_future {
                0
            } else {
                daily_totals.get(&day_idx).copied().unwrap_or(0)
            };
            if !is_future {
                running_cumulative = running_cumulative.saturating_add(daily);
                if daily > max_daily_tokens {
                    max_daily_tokens = daily;
                }
                if running_cumulative > max_cumulative_tokens {
                    max_cumulative_tokens = running_cumulative;
                }
            }
            *slot = HeatmapCell {
                week_idx,
                dow_sunday_first: dow,
                unix_day: day_idx,
                year,
                month,
                day,
                daily_tokens: daily,
                weekly_tokens: week_sum,
                cumulative_tokens: if is_future { 0 } else { running_cumulative },
                is_future,
            };
        }

        columns.push(col);
    }

    if raw_month_anchors.len() > 12 {
        let excess = raw_month_anchors.len() - 12;
        raw_month_anchors.drain(0..excess);
    }

    // Prevent visual collision if two month anchors land within < 3 columns of each other.
    let mut month_anchors: Vec<(usize, u32)> = Vec::with_capacity(raw_month_anchors.len());
    for (week_idx, month) in raw_month_anchors {
        if let Some(&(prev_week, _)) = month_anchors.last() {
            if week_idx.saturating_sub(prev_week) < 3 {
                continue;
            }
        }
        month_anchors.push((week_idx, month));
    }

    UsageHeatmapGrid {
        columns,
        month_anchors,
        max_daily_tokens,
        max_weekly_tokens,
        max_cumulative_tokens,
    }
}

fn build_donut_slices(
    ranked_models: &[(String, u64)],
    total_tokens: u64,
    other_label: &str,
) -> Vec<UsageModelSlice> {
    if ranked_models.is_empty() || total_tokens == 0 {
        return Vec::new();
    }

    let mut slices = Vec::new();
    if ranked_models.len() <= MAX_DONUT_SLICES {
        for (idx, (label, tokens)) in ranked_models.iter().enumerate() {
            slices.push(UsageModelSlice {
                label: label.clone(),
                tokens: *tokens,
                share_ratio: (*tokens as f64 / total_tokens as f64) as f32,
                palette_idx: idx % 7,
                is_other_tail: false,
            });
        }
    } else {
        let head_count = MAX_DONUT_SLICES - 1;
        for (idx, (label, tokens)) in ranked_models.iter().take(head_count).enumerate() {
            slices.push(UsageModelSlice {
                label: label.clone(),
                tokens: *tokens,
                share_ratio: (*tokens as f64 / total_tokens as f64) as f32,
                palette_idx: idx % 7,
                is_other_tail: false,
            });
        }
        let tail_tokens: u64 = ranked_models.iter().skip(head_count).map(|(_, t)| *t).sum();
        if tail_tokens > 0 {
            slices.push(UsageModelSlice {
                label: other_label.to_string(),
                tokens: tail_tokens,
                share_ratio: (tail_tokens as f64 / total_tokens as f64) as f32,
                palette_idx: 6,
                is_other_tail: true,
            });
        }
    }

    slices
}

fn build_trend_chart(
    range: UsageTrendRange,
    today_day: i64,
    ranked_models: &[(String, u64)],
    daily_totals: &BTreeMap<i64, u64>,
    daily_by_model: &BTreeMap<(i64, String), u64>,
    other_label: &str,
) -> UsageTrendChartData {
    let num_days = range.days();
    let start_day = today_day - (num_days as i64 - 1);

    let mut day_labels = Vec::with_capacity(num_days);
    let mut iso_dates = Vec::with_capacity(num_days);
    let mut totals_vec = Vec::with_capacity(num_days);

    for offset in 0..num_days {
        let d = start_day + (offset as i64);
        let (year, month, day) = civil_from_unix_day(d);
        day_labels.push(format!("{month:02}/{day:02}"));
        iso_dates.push(format!("{year:04}-{month:02}-{day:02}"));
        totals_vec.push(daily_totals.get(&d).copied().unwrap_or(0));
    }

    let mut series = Vec::new();
    let head_count = if ranked_models.len() > MAX_TREND_SERIES {
        MAX_TREND_SERIES - 1
    } else {
        ranked_models.len()
    };

    for (idx, (model_name, _)) in ranked_models.iter().take(head_count).enumerate() {
        let mut vals = Vec::with_capacity(num_days);
        let mut sum = 0_u64;
        for offset in 0..num_days {
            let d = start_day + (offset as i64);
            let v = daily_by_model
                .get(&(d, model_name.clone()))
                .copied()
                .unwrap_or(0);
            vals.push(v);
            sum = sum.saturating_add(v);
        }
        if sum > 0 {
            series.push(UsageTrendSeries {
                label: model_name.clone(),
                palette_idx: idx % 7,
                daily_values: vals,
                total_tokens: sum,
            });
        }
    }

    if ranked_models.len() > head_count {
        let mut tail_vals = vec![0_u64; num_days];
        let mut tail_sum = 0_u64;
        for (model_name, _) in ranked_models.iter().skip(head_count) {
            for (offset, slot) in tail_vals.iter_mut().enumerate() {
                let d = start_day + (offset as i64);
                let v = daily_by_model
                    .get(&(d, model_name.clone()))
                    .copied()
                    .unwrap_or(0);
                *slot = slot.saturating_add(v);
                tail_sum = tail_sum.saturating_add(v);
            }
        }
        if tail_sum > 0 {
            series.push(UsageTrendSeries {
                label: other_label.to_string(),
                palette_idx: 6,
                daily_values: tail_vals,
                total_tokens: tail_sum,
            });
        }
    }

    // so overlapping per-model curves occupy full vertical dynamic range.
    let single_series_peak_y = series
        .iter()
        .flat_map(|s| s.daily_values.iter().copied())
        .max()
        .unwrap_or_else(|| totals_vec.iter().copied().max().unwrap_or(0));

    UsageTrendChartData {
        range,
        day_labels,
        iso_dates,
        daily_totals: totals_vec,
        series,
        single_series_peak_y,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_usage_stats_snapshot, civil_from_unix_day, format_compact_token_parts,
        select_x_tick_indices, sunday_first_dow, UsageActivityMode, UsageSessionSample,
        MAX_DONUT_SLICES,
    };

    #[test]
    fn civil_date_and_sunday_first_weekday_match_calendar_truth() {
        assert_eq!(civil_from_unix_day(0), (1970, 1, 1));
        assert_eq!(sunday_first_dow(0), 4); // Thursday
        assert_eq!(sunday_first_dow(3), 0); // 1970-01-04 Sunday
    }

    #[test]
    fn usage_snapshot_enforces_donut_cap_single_series_peak_and_52_weeks() {
        let day_ms = 86_400_000_i64;
        let now_ms = 20_000 * day_ms;
        let mut samples = Vec::new();
        for idx in 0..8_usize {
            samples.push(UsageSessionSample {
                timestamp_ms: now_ms - ((idx as i64 % 4) * day_ms),
                model: format!("model-{idx}"),
                explicit_tokens: ((idx + 1) as u64) * 1_000,
                fallback_chars: 0,
                message_count: 4,
            });
        }
        // Fallback character estimation (`ESTIMATED_TOKEN_CHAR_DIVISOR = 3`)
        samples.push(UsageSessionSample {
            timestamp_ms: now_ms,
            model: "model-7".to_string(),
            explicit_tokens: 0,
            fallback_chars: 300,
            message_count: 2,
        });

        let snap = build_usage_stats_snapshot(&samples, now_ms, 0, "Other");
        assert_eq!(snap.heatmap.columns.len(), 52);
        assert!(snap.heatmap.month_anchors.len() <= 12);
        assert_eq!(snap.donut_slices.len(), MAX_DONUT_SLICES);
        assert!(snap.donut_slices.last().expect("tail slice").is_other_tail);
        assert_eq!(snap.kpis.current_streak_days, 4);
        assert_eq!(snap.kpis.top_model.as_deref(), Some("model-7"));
        assert_eq!(snap.kpis.top_model_tokens, 8_100);

        // On `now_ms` (`offset = 29`), multiple models contributed tokens, yet `single_series_peak_y`
        // equals the highest individual series day value rather than the stacked daily total.
        let max_total_day = *snap.trend_30d.daily_totals.iter().max().unwrap();
        assert!(snap.trend_30d.single_series_peak_y < max_total_day);
        assert_eq!(snap.trend_30d.single_series_peak_y, 8_000);

        let last_cell = &snap.heatmap.columns[51][sunday_first_dow(20_000)];
        assert!(!last_cell.is_future);
        assert!(last_cell.value_for_mode(UsageActivityMode::Cumulative) >= 36_100);
    }

    #[test]
    fn compact_token_parts_and_x_ticks_preserve_boundaries() {
        assert_eq!(
            format_compact_token_parts(24_500, true),
            ("2.45".to_string(), "万 tokens")
        );
        assert_eq!(
            format_compact_token_parts(24_500, false),
            ("24.5K".to_string(), "tokens")
        );

        let ticks = select_x_tick_indices(30, 260.0);
        assert_eq!(ticks.first().copied(), Some(0));
        assert_eq!(ticks.last().copied(), Some(29));
        assert!(ticks.len() <= 5);
    }
}
