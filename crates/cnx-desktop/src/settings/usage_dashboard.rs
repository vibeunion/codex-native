use super::*;
use crate::usage_stats_model::{
    build_usage_stats_snapshot, format_compact_axis_number, format_compact_token_parts,
    format_grouped_u64, month_short_label, select_x_tick_indices, HeatmapCell, UsageActivityMode,
    UsageModelSlice, UsageSessionSample, UsageStatsSnapshot, UsageTrendChartData, UsageTrendRange,
    HEATMAP_DAYS_PER_WEEK, HEATMAP_WEEKS,
};

fn parse_iso_date_to_ms(date_str: &str) -> Option<i64> {
    let mut parts = date_str.trim().split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let unix_day = era * 146_097 + doe - 719_468;
    Some(unix_day * 86_400_000 + 43_200_000)
}

fn normalize_ts_to_ms(raw_ts: i64, fallback_ms: i64) -> i64 {
    if raw_ts <= 0 {
        fallback_ms
    } else if raw_ts > 100_000_000_000 {
        raw_ts
    } else {
        raw_ts.saturating_mul(1_000)
    }
}

fn estimate_session_chars(session: &Session) -> usize {
    session
        .messages
        .iter()
        .map(|m| {
            m.content.len()
                + m.reasoning.as_ref().map_or(0, String::len)
                + m.tool_result.as_ref().map_or(0, |r| r.output.len())
        })
        .sum()
}

fn local_tz_offset_secs() -> i64 {
    #[cfg(unix)]
    unsafe {
        let now_t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if !libc::localtime_r(&now_t, &mut tm).is_null() {
            return tm.tm_gmtoff;
        }
    }
    0
}

fn push_thick_segment(
    builder: &mut gpui::PathBuilder,
    p0: Point<Pixels>,
    p1: Point<Pixels>,
    half_thickness: f32,
) {
    let x0 = f32::from(p0.x);
    let y0 = f32::from(p0.y);
    let x1 = f32::from(p1.x);
    let y1 = f32::from(p1.y);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.25 {
        return;
    }
    let nx = (-dy / len) * half_thickness;
    let ny = (dx / len) * half_thickness;
    builder.move_to(point(px(x0 + nx), px(y0 + ny)));
    builder.line_to(point(px(x1 + nx), px(y1 + ny)));
    builder.line_to(point(px(x1 - nx), px(y1 - ny)));
    builder.line_to(point(px(x0 - nx), px(y0 - ny)));
    builder.close();
}

fn build_annular_sector_path(
    center: Point<Pixels>,
    outer_r: f32,
    inner_r: f32,
    start_angle_rad: f32,
    end_angle_rad: f32,
) -> Option<gpui::Path> {
    let span = (end_angle_rad - start_angle_rad).max(0.0);
    if span <= 0.001 || outer_r <= inner_r {
        return None;
    }
    let steps = ((span * 24.0).ceil() as usize).clamp(6, 72);
    let cx_px = f32::from(center.x);
    let cy_px = f32::from(center.y);
    let mut builder = gpui::PathBuilder::fill();

    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_angle_rad + span * t;
        let p = point(px(cx_px + outer_r * a.cos()), px(cy_px + outer_r * a.sin()));
        if i == 0 {
            builder.move_to(p);
        } else {
            builder.line_to(p);
        }
    }
    for i in (0..=steps).rev() {
        let t = i as f32 / steps as f32;
        let a = start_angle_rad + span * t;
        let p = point(px(cx_px + inner_r * a.cos()), px(cy_px + inner_r * a.sin()));
        builder.line_to(p);
    }
    builder.close();
    builder.build().ok()
}

impl PiDesktopApp {
    fn collect_usage_stats_snapshot(&self) -> UsageStatsSnapshot {
        let now_ms = Self::now_unix_ms();
        let tz_offset = local_tz_offset_secs();
        let default_model = if self.model_identifier.trim().is_empty() {
            "unknown".to_string()
        } else {
            self.model_identifier.clone()
        };

        let mut samples = Vec::new();
        let mut seen_session_ids = HashSet::new();
        let mut session_token_sum = 0_u64;

        // 1. Active session
        seen_session_ids.insert(self.session.id.clone());
        {
            let explicit = if self.tokens_used > 0 {
                self.tokens_used as u64
            } else {
                self.task_states
                    .get(&self.session.id)
                    .map_or(0, |st| st.tokens as u64)
            };
            let chars = estimate_session_chars(&self.session);
            if explicit > 0 || chars > 0 || !self.session.messages.is_empty() {
                let sample = UsageSessionSample {
                    timestamp_ms: normalize_ts_to_ms(self.session.updated_at, now_ms),
                    model: self
                        .session
                        .model
                        .clone()
                        .unwrap_or_else(|| default_model.clone()),
                    explicit_tokens: explicit,
                    fallback_chars: chars,
                    message_count: self.session.messages.len(),
                };
                session_token_sum = session_token_sum.saturating_add(sample.effective_tokens());
                samples.push(sample);
            }
        }

        // 2. Loaded sessions in memory
        for (id, sess) in &self.session_history {
            if !seen_session_ids.insert(id.clone()) {
                continue;
            }
            let explicit = self
                .task_states
                .get(id)
                .map_or(0, |st| st.tokens as u64);
            let chars = estimate_session_chars(sess);
            if explicit > 0 || chars > 0 || !sess.messages.is_empty() {
                let sample = UsageSessionSample {
                    timestamp_ms: normalize_ts_to_ms(sess.updated_at, now_ms),
                    model: sess.model.clone().unwrap_or_else(|| default_model.clone()),
                    explicit_tokens: explicit,
                    fallback_chars: chars,
                    message_count: sess.messages.len(),
                };
                session_token_sum = session_token_sum.saturating_add(sample.effective_tokens());
                samples.push(sample);
            }
        }

        // 3. Externalized session summaries
        for (id, sum) in &self.session_summaries {
            if !seen_session_ids.insert(id.clone()) {
                continue;
            }
            let explicit = self
                .task_states
                .get(id)
                .map_or(0, |st| st.tokens as u64);
            // Conservative character fallback when an archived/externalized summary has messages
            // without loaded body (`~180 chars` per message -> `60 tokens` at divisor 3).
            let est_chars = if explicit == 0 {
                sum.message_count.saturating_mul(180)
            } else {
                0
            };
            if explicit > 0 || sum.message_count > 0 {
                let sample = UsageSessionSample {
                    timestamp_ms: normalize_ts_to_ms(sum.updated_at, now_ms),
                    model: sum.model.clone().unwrap_or_else(|| default_model.clone()),
                    explicit_tokens: explicit,
                    fallback_chars: est_chars,
                    message_count: sum.message_count,
                };
                session_token_sum = session_token_sum.saturating_add(sample.effective_tokens());
                samples.push(sample);
            }
        }

        // 4. Reconcile explicit `usage_ledger` surplus if ledger recorded historical turns
        // whose sessions were later deleted.
        let ledger_total: u64 = self
            .aux_ui
            .usage_ledger
            .iter()
            .map(|e| e.input_tokens.saturating_add(e.output_tokens))
            .sum();
        if ledger_total > session_token_sum {
            let ratio = (ledger_total - session_token_sum) as f64 / (ledger_total.max(1) as f64);
            for entry in &self.aux_ui.usage_ledger {
                let raw = entry.input_tokens.saturating_add(entry.output_tokens);
                let delta = ((raw as f64) * ratio).round() as u64;
                if delta == 0 {
                    continue;
                }
                if let Some(ts_ms) = parse_iso_date_to_ms(&entry.date) {
                    samples.push(UsageSessionSample {
                        timestamp_ms: ts_ms,
                        model: entry.model.clone(),
                        explicit_tokens: delta,
                        fallback_chars: 0,
                        message_count: 1,
                    });
                }
            }
        }

        let other_lbl = self.tr("其他模型", "Other");
        build_usage_stats_snapshot(&samples, now_ms, tz_offset, other_lbl)
    }

    pub(super) fn render_usage_dashboard(&self, c: &ThemeColors, cx: &mut Context<Self>) -> Div {
        let snap = self.collect_usage_stats_snapshot();
        let is_zh = self.language == Language::Chinese;

        div()
            .v_flex()
            .w_full()
            .gap(px(16.))
            .child(self.render_usage_kpi_grid(&snap, is_zh, c))
            .child(self.render_usage_heatmap_card(&snap, is_zh, c, cx))
            .child(self.render_usage_trend_card(&snap, is_zh, c, cx))
            .child(self.render_usage_donut_card(&snap, is_zh, c))
    }

    fn render_usage_kpi_grid(
        &self,
        snap: &UsageStatsSnapshot,
        is_zh: bool,
        c: &ThemeColors,
    ) -> Div {
        let k = &snap.kpis;
        let (tot_num, tot_unit) = format_compact_token_parts(k.total_tokens, is_zh);
        let (long_num, long_unit) = format_compact_token_parts(k.longest_session_tokens, is_zh);
        let top_model_str = k
            .top_model
            .clone()
            .unwrap_or_else(|| self.tr("暂无", "None").to_string());
        let (top_num, top_unit) = format_compact_token_parts(k.top_model_tokens, is_zh);

        let kpi_card = |label: &'static str,
                        mono_primary: String,
                        sans_unit: Option<&'static str>,
                        sub_note: Option<String>,
                        is_text_primary: bool|
         -> Div {
            div()
                .flex_1()
                .min_w(px(176.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgba(c.settings_border))
                .bg(rgb(c.card_bg))
                .px(px(16.))
                .py(px(14.))
                .v_flex()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(self.ui_text(12.))
                        .text_color(rgba(c.muted_foreground))
                        .child(label),
                )
                .child(
                    div()
                        .h_flex()
                        .items_baseline()
                        .gap(px(4.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(self.ui_text(if is_text_primary { 16. } else { 20. }))
                                .font_semibold()
                                .when(!is_text_primary, |d| {
                                    d.font_family(crate::theme::MONO_FONT_FAMILY)
                                        .font_features(crate::theme::tabular_nums())
                                })
                                .text_color(rgb(c.text_primary))
                                .truncate()
                                .child(mono_primary),
                        )
                        .when_some(sans_unit, |row, u| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(self.ui_text(11.5))
                                    .font_family(crate::theme::UI_FONT_FAMILY)
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(u),
                            )
                        }),
                )
                .when_some(sub_note, |col, note| {
                    col.child(
                        div()
                            .text_size(self.ui_text(11.))
                            .text_color(rgba(c.foreground_subtlest))
                            .truncate()
                            .child(note),
                    )
                })
        };

        let top_sub = if k.top_model_tokens > 0 {
            Some(format!("{top_num} {top_unit}"))
        } else {
            None
        };
        let long_sub = if k.longest_session_messages > 0 {
            Some(if is_zh {
                format!("{} 条消息", k.longest_session_messages)
            } else {
                format!("{} messages", k.longest_session_messages)
            })
        } else {
            None
        };

        div()
            .h_flex()
            .flex_wrap()
            .w_full()
            .gap(px(10.))
            .child(kpi_card(
                self.tr("总计消耗", "Total Tokens"),
                tot_num,
                Some(tot_unit),
                Some(format!("{} tokens", format_grouped_u64(k.total_tokens))),
                false,
            ))
            .child(kpi_card(
                self.tr("会话总数", "Sessions"),
                format_grouped_u64(k.total_sessions as u64),
                Some(self.tr("个会话", "threads")),
                None,
                false,
            ))
            .child(kpi_card(
                self.tr("活跃天数", "Active Days"),
                format_grouped_u64(k.active_days as u64),
                Some(self.tr("天", "days")),
                None,
                false,
            ))
            .child(kpi_card(
                self.tr("主力模型", "Top Model"),
                top_model_str,
                None,
                top_sub,
                true,
            ))
            .child(kpi_card(
                self.tr("最长单会话", "Longest Session"),
                long_num,
                Some(long_unit),
                long_sub,
                false,
            ))
            .child(kpi_card(
                self.tr("连续活跃", "Current Streak"),
                k.current_streak_days.to_string(),
                Some(self.tr("天", "days")),
                None,
                false,
            ))
    }

    fn render_usage_segmented_pills<T: Copy + PartialEq + 'static>(
        &self,
        id_prefix: &'static str,
        current: T,
        items: &[(T, &'static str)],
        c: &ThemeColors,
        on_select: impl Fn(&mut Self, T, &mut Context<Self>) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .h(px(28.))
            .p(px(2.))
            .rounded(px(8.))
            .bg(rgba(c.card_user_bg))
            .border_1()
            .border_color(rgba(c.settings_border))
            .h_flex()
            .items_center()
            .gap(px(2.))
            .children(items.iter().enumerate().map(|(idx, (mode_val, label))| {
                let active = *mode_val == current;
                let val_copy = *mode_val;
                div()
                    .id(SharedString::from(format!("{id_prefix}-{idx}")))
                    .h(px(24.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .h_flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(rgb(c.card_bg))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                    })
                    .when(!active, |d| d.hover(|s| s.bg(rgba(c.hover))))
                    .text_size(self.ui_text(12.))
                    .when(active, |d| {
                        d.font_semibold().text_color(rgb(c.text_primary))
                    })
                    .when(!active, |d| {
                        d.font_medium().text_color(rgba(c.muted_foreground))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_select(this, val_copy, cx);
                    }))
                    .child(*label)
            }))
    }

    fn render_usage_heatmap_card(
        &self,
        snap: &UsageStatsSnapshot,
        is_zh: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let mode = self.settings_ui.usage_activity_mode;
        let grid = &snap.heatmap;
        let hovered = self.settings_ui.usage_hovered_cell;
        let whole_col_hover = matches!(
            mode,
            UsageActivityMode::Weekly | UsageActivityMode::Cumulative
        );

        let base_rgb = match mode {
            UsageActivityMode::Cumulative => c.link,
            _ => c.accent_green,
        };
        let cell_fill = |level: u8, is_future: bool| -> Hsla {
            if is_future {
                return rgba(0x00000000).into();
            }
            match level {
                0 => rgba(c.card_user_bg).into(),
                1 => Hsla::from(rgb(base_rgb)).opacity(0.26),
                2 => Hsla::from(rgb(base_rgb)).opacity(0.50),
                3 => Hsla::from(rgb(base_rgb)).opacity(0.76),
                _ => Hsla::from(rgb(base_rgb)),
            }
        };

        // Resolve hovered cell or default to today's cell in week 51.
        let inspected: Option<HeatmapCell> = hovered
            .and_then(|(w, d)| grid.columns.get(w).and_then(|col| col.get(d)).copied())
            .filter(|cell| !cell.is_future)
            .or_else(|| {
                grid.columns
                    .last()
                    .and_then(|col| col.iter().rev().find(|cell| !cell.is_future).copied())
            });

        let (inspect_line_1, inspect_num, inspect_unit) = if let Some(cell) = inspected {
            let val = cell.value_for_mode(mode);
            let (num, unit) = format_compact_token_parts(val, is_zh);
            let line1 = match mode {
                UsageActivityMode::Daily => cell.iso_date(),
                UsageActivityMode::Weekly => {
                    let (ws, we) = grid
                        .week_range_dates(cell.week_idx)
                        .unwrap_or_else(|| (cell.iso_date(), cell.iso_date()));
                    format!("{ws} ~ {we}")
                }
                UsageActivityMode::Cumulative => {
                    let prefix = self.tr("截至", "Through");
                    format!("{prefix} {}", cell.iso_date())
                }
            };
            (line1, num, unit)
        } else {
            ("--".to_string(), "0".to_string(), "tokens")
        };

        // Build 52-slot month header aligned 1:1 with the 52 equal-flex week columns.
        let mut month_by_col: [Option<&'static str>; HEATMAP_WEEKS] = [None; HEATMAP_WEEKS];
        for &(week_idx, month) in &grid.month_anchors {
            if week_idx < HEATMAP_WEEKS {
                month_by_col[week_idx] = Some(month_short_label(month, is_zh));
            }
        }

        let dow_labels = if is_zh {
            ["日", "一", "", "三", "", "五", ""]
        } else {
            ["Sun", "Mon", "", "Wed", "", "Fri", ""]
        };

        card(c).child(
            div()
                .p(px(16.))
                .v_flex()
                .gap(px(12.))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(self.ui_text(14.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .child(self.tr(
                                            "52 周 Token 活跃热力图",
                                            "52-Week Token Activity",
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(self.ui_text(12.))
                                        .text_color(rgba(c.muted_foreground))
                                        .child(self.tr(
                                            "周日为首行（7 × 52），悬浮任意单元格可检视当日、当周或累计消耗。",
                                            "Sunday-first 7 × 52 grid. Hover any cell to inspect daily, weekly, or cumulative volume.",
                                        )),
                                ),
                        )
                        .child(self.render_usage_segmented_pills(
                            "usage-heatmap-mode",
                            mode,
                            &[
                                (UsageActivityMode::Daily, self.tr("按日", "Daily")),
                                (UsageActivityMode::Weekly, self.tr("按周", "Weekly")),
                                (
                                    UsageActivityMode::Cumulative,
                                    self.tr("累计", "Cumulative"),
                                ),
                            ],
                            c,
                            |this, next_mode, cx| {
                                this.settings_ui.usage_activity_mode = next_mode;
                                cx.notify();
                            },
                            cx,
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .v_flex()
                        .gap(px(4.))
                        // Month anchor labels row
                        .child(
                            div()
                                .w_full()
                                .h(px(16.))
                                .h_flex()
                                .items_center()
                                .gap(px(2.))
                                .child(div().w(px(26.)).flex_shrink_0())
                                .children((0..HEATMAP_WEEKS).map(|w_idx| {
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .when_some(month_by_col[w_idx], |d, lbl| {
                                            d.child(
                                                div()
                                                    .whitespace_nowrap()
                                                    .text_size(px(10.5))
                                                    .text_color(rgba(c.foreground_subtlest))
                                                    .child(lbl),
                                            )
                                        })
                                })),
                        )
                        // Weekday axis + 52 equal-flex columns (`0` horizontal scrollbar!)
                        .child(
                            div()
                                .w_full()
                                .h_flex()
                                .items_stretch()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .w(px(26.))
                                        .flex_shrink_0()
                                        .v_flex()
                                        .justify_between()
                                        .gap(px(2.))
                                        .children((0..HEATMAP_DAYS_PER_WEEK).map(|dow| {
                                            div()
                                                .h(px(11.))
                                                .h_flex()
                                                .items_center()
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtlest))
                                                .child(dow_labels[dow])
                                        })),
                                )
                                .children(grid.columns.iter().enumerate().map(|(w_idx, col)| {
                                    let col_highlighted = whole_col_hover
                                        && hovered.is_some_and(|(hw, _)| hw == w_idx);
                                    div()
                                        .id(SharedString::from(format!("heatmap-week-{w_idx}")))
                                        .flex_1()
                                        .min_w_0()
                                        .v_flex()
                                        .gap(px(2.))
                                        .rounded(px(3.))
                                        .when(col_highlighted, |d| d.bg(rgba(c.selected)))
                                        .children(col.iter().enumerate().map(|(dow, cell)| {
                                            let level = grid.intensity_level(cell, mode);
                                            let cell_hovered = hovered == Some((w_idx, dow));
                                            let is_future = cell.is_future;
                                            div()
                                                .id(SharedString::from(format!(
                                                    "hm-c-{w_idx}-{dow}"
                                                )))
                                                .w_full()
                                                .h(px(11.))
                                                .rounded(px(2.5))
                                                .bg(cell_fill(level, is_future))
                                                .when(
                                                    !is_future
                                                        && (cell_hovered || col_highlighted),
                                                    |d| {
                                                        d.border_1().border_color(rgba(
                                                            c.dock_border_active,
                                                        ))
                                                    },
                                                )
                                                .when(!is_future, |d| {
                                                    d.cursor_pointer().on_hover(cx.listener(
                                                        move |this, is_hovered: &bool, _, cx| {
                                                            if *is_hovered {
                                                                if this
                                                                    .settings_ui
                                                                    .usage_hovered_cell
                                                                    != Some((w_idx, dow))
                                                                {
                                                                    this.settings_ui
                                                                        .usage_hovered_cell =
                                                                        Some((w_idx, dow));
                                                                    cx.notify();
                                                                }
                                                            } else if this
                                                                .settings_ui
                                                                .usage_hovered_cell
                                                                == Some((w_idx, dow))
                                                            {
                                                                this.settings_ui
                                                                    .usage_hovered_cell = None;
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                                })
                                        }))
                                })),
                        ),
                )
                // Bottom bar: 2-line `rounded-xl` inspection readout + intensity legend
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .pt(px(2.))
                        .child(
                            div()
                                .rounded(px(12.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .bg(rgba(c.card_user_bg))
                                .px(px(12.))
                                .py(px(6.))
                                .v_flex()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_color(rgba(c.muted_foreground))
                                        .child(inspect_line_1),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_baseline()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_semibold()
                                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                                .font_features(crate::theme::tabular_nums())
                                                .text_color(rgb(c.text_primary))
                                                .child(inspect_num),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_family(crate::theme::UI_FONT_FAMILY)
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(inspect_unit),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(self.tr("低", "Less")),
                                )
                                .children((0_u8..=4_u8).map(|lvl| {
                                    div()
                                        .w(px(10.))
                                        .h(px(10.))
                                        .rounded(px(2.5))
                                        .bg(cell_fill(lvl, false))
                                }))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(self.tr("高", "More")),
                                ),
                        ),
                ),
        )
    }

    fn render_usage_trend_card(
        &self,
        snap: &UsageStatsSnapshot,
        is_zh: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let range = self.settings_ui.usage_trend_range;
        let chart: &UsageTrendChartData = match range {
            UsageTrendRange::Days7 => &snap.trend_7d,
            UsageTrendRange::Days30 => &snap.trend_30d,
        };
        let peak_y = chart.single_series_peak_y.max(1);
        let mid_y = peak_y / 2;
        let num_days = chart.day_labels.len().max(1);
        let hovered_day = self
            .settings_ui
            .usage_hovered_trend_day
            .filter(|&d| d < num_days);

        let inspected_idx = hovered_day.unwrap_or_else(|| num_days.saturating_sub(1));
        let inspected_date = chart
            .iso_dates
            .get(inspected_idx)
            .cloned()
            .unwrap_or_default();
        let inspected_total = chart.daily_totals.get(inspected_idx).copied().unwrap_or(0);
        let (insp_num, insp_unit) = format_compact_token_parts(inspected_total, is_zh);

        let palette = c.usage_chart_palette;
        let grid_line_col: Hsla = rgba(c.settings_border).into();
        let series_clone = chart.series.clone();

        // Adaptive X-axis ticks (conservative 480px floor so narrow windows never overlap dates).
        let x_ticks = select_x_tick_indices(num_days, 520.0);

        card(c).child(
            div()
                .p(px(16.))
                .v_flex()
                .gap(px(12.))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(self.ui_text(14.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .child(self.tr(
                                            "模型日消耗连续趋势",
                                            "Daily Token Trend by Model",
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_baseline()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                                .text_color(rgba(c.muted_foreground))
                                                .child(inspected_date),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_semibold()
                                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                                .font_features(crate::theme::tabular_nums())
                                                .text_color(rgb(c.text_primary))
                                                .child(insp_num),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_family(crate::theme::UI_FONT_FAMILY)
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(insp_unit),
                                        ),
                                ),
                        )
                        .child(self.render_usage_segmented_pills(
                            "usage-trend-range",
                            range,
                            &[
                                (UsageTrendRange::Days7, self.tr("近 7 天", "7d")),
                                (UsageTrendRange::Days30, self.tr("近 30 天", "30d")),
                            ],
                            c,
                            |this, next_range, cx| {
                                this.settings_ui.usage_trend_range = next_range;
                                this.settings_ui.usage_hovered_trend_day = None;
                                cx.notify();
                            },
                            cx,
                        )),
                )
                // Series legend pills
                .when(!chart.series.is_empty(), |col| {
                    col.child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(14.))
                            .gap_y(px(6.))
                            .children(chart.series.iter().map(|s| {
                                let col_hex = palette[s.palette_idx % palette.len()];
                                let day_val =
                                    s.daily_values.get(inspected_idx).copied().unwrap_or(0);
                                let (s_num, s_unit) = format_compact_token_parts(day_val, is_zh);
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .w(px(8.))
                                            .h(px(8.))
                                            .rounded_full()
                                            .bg(rgb(col_hex)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(c.text_primary))
                                            .child(s.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .font_features(crate::theme::tabular_nums())
                                            .text_color(rgba(c.muted_foreground))
                                            .child(format!("{s_num} {s_unit}")),
                                    )
                            })),
                    )
                })
                // Y-axis + Pure-GPUI Canvas Trend Plot + Hover Column Hitboxes
                .child(
                    div()
                        .w_full()
                        .h(px(184.))
                        .h_flex()
                        .items_stretch()
                        .gap(px(8.))
                        .child(
                            div()
                                .w(px(46.))
                                .flex_shrink_0()
                                .v_flex()
                                .justify_between()
                                .py(px(2.))
                                .text_size(px(10.5))
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .font_features(crate::theme::tabular_nums())
                                .text_color(rgba(c.foreground_subtlest))
                                .child(
                                    div()
                                        .text_right()
                                        .child(format_compact_axis_number(peak_y, is_zh)),
                                )
                                .child(
                                    div()
                                        .text_right()
                                        .child(format_compact_axis_number(mid_y, is_zh)),
                                )
                                .child(div().text_right().child("0")),
                        )
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(
                                    gpui::canvas(
                                        move |_, _, _| {},
                                        move |bounds, _, window, _| {
                                            let left = f32::from(bounds.origin.x);
                                            let top = f32::from(bounds.origin.y) + 6.0;
                                            let width = f32::from(bounds.size.width).max(10.0);
                                            let height =
                                                (f32::from(bounds.size.height) - 12.0).max(10.0);

                                            // Horizontal gridlines (0%, 50%, 100%)
                                            for frac in [0.0_f32, 0.5, 1.0] {
                                                let gy = top + height * frac;
                                                let mut gline = gpui::PathBuilder::fill();
                                                gline.move_to(point(px(left), px(gy)));
                                                gline.line_to(point(px(left + width), px(gy)));
                                                gline.line_to(point(
                                                    px(left + width),
                                                    px(gy + 1.0),
                                                ));
                                                gline.line_to(point(px(left), px(gy + 1.0)));
                                                gline.close();
                                                if let Ok(p) = gline.build() {
                                                    window.paint_path(p, grid_line_col);
                                                }
                                            }

                                            let denom_x = (num_days.saturating_sub(1)).max(1) as f32;
                                            let x_at = |i: usize| -> f32 {
                                                if num_days <= 1 {
                                                    left + width * 0.5
                                                } else {
                                                    left + (i as f32 / denom_x) * width
                                                }
                                            };
                                            let y_at = |v: u64| -> f32 {
                                                let ratio =
                                                    (v as f32 / peak_y as f32).clamp(0.0, 1.0);
                                                top + height * (1.0 - ratio)
                                            };

                                            // Vertical hover cursor hairline
                                            if let Some(h_idx) = hovered_day {
                                                let hx = x_at(h_idx);
                                                let mut vline = gpui::PathBuilder::fill();
                                                vline.move_to(point(px(hx - 0.5), px(top)));
                                                vline.line_to(point(px(hx + 0.5), px(top)));
                                                vline.line_to(point(
                                                    px(hx + 0.5),
                                                    px(top + height),
                                                ));
                                                vline.line_to(point(
                                                    px(hx - 0.5),
                                                    px(top + height),
                                                ));
                                                vline.close();
                                                if let Ok(p) = vline.build() {
                                                    window.paint_path(p, grid_line_col);
                                                }
                                            }

                                            // Soft translucent area + 2px crisp polyline per model
                                            for s in &series_clone {
                                                if s.daily_values.is_empty() {
                                                    continue;
                                                }
                                                let hex = palette[s.palette_idx % palette.len()];
                                                let area_col = Hsla::from(rgb(hex)).opacity(0.10);
                                                let stroke_col = Hsla::from(rgb(hex));

                                                if s.daily_values.len() >= 2 {
                                                    let mut area = gpui::PathBuilder::fill();
                                                    area.move_to(point(
                                                        px(x_at(0)),
                                                        px(top + height),
                                                    ));
                                                    for (i, &v) in
                                                        s.daily_values.iter().enumerate()
                                                    {
                                                        area.line_to(point(
                                                            px(x_at(i)),
                                                            px(y_at(v)),
                                                        ));
                                                    }
                                                    area.line_to(point(
                                                        px(x_at(s.daily_values.len() - 1)),
                                                        px(top + height),
                                                    ));
                                                    area.close();
                                                    if let Ok(p) = area.build() {
                                                        window.paint_path(p, area_col);
                                                    }

                                                    let mut stroke = gpui::PathBuilder::fill();
                                                    for i in 0..(s.daily_values.len() - 1) {
                                                        let p0 = point(
                                                            px(x_at(i)),
                                                            px(y_at(s.daily_values[i])),
                                                        );
                                                        let p1 = point(
                                                            px(x_at(i + 1)),
                                                            px(y_at(s.daily_values[i + 1])),
                                                        );
                                                        push_thick_segment(&mut stroke, p0, p1, 1.1);
                                                    }
                                                    if let Ok(p) = stroke.build() {
                                                        window.paint_path(p, stroke_col);
                                                    }
                                                }

                                                // Active data vertex dots on non-zero or hovered days
                                                for (i, &v) in s.daily_values.iter().enumerate() {
                                                    if v == 0 && hovered_day != Some(i) {
                                                        continue;
                                                    }
                                                    let r = if hovered_day == Some(i) {
                                                        3.2_f32
                                                    } else {
                                                        2.0_f32
                                                    };
                                                    let cx_p = x_at(i);
                                                    let cy_p = y_at(v);
                                                    let mut dot = gpui::PathBuilder::fill();
                                                    for step in 0..12 {
                                                        let ang = (step as f32 / 12.0)
                                                            * std::f32::consts::TAU;
                                                        let dp = point(
                                                            px(cx_p + r * ang.cos()),
                                                            px(cy_p + r * ang.sin()),
                                                        );
                                                        if step == 0 {
                                                            dot.move_to(dp);
                                                        } else {
                                                            dot.line_to(dp);
                                                        }
                                                    }
                                                    dot.close();
                                                    if let Ok(p) = dot.build() {
                                                        window.paint_path(p, stroke_col);
                                                    }
                                                }
                                            }
                                        },
                                    )
                                    .size_full(),
                                )
                                // Invisible equal-flex hover columns for instant day scrubbing
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .h_flex()
                                        .children((0..num_days).map(|d_idx| {
                                            div()
                                                .id(SharedString::from(format!(
                                                    "trend-hover-{d_idx}"
                                                )))
                                                .flex_1()
                                                .h_full()
                                                .on_hover(cx.listener(
                                                    move |this, is_hov: &bool, _, cx| {
                                                        if *is_hov {
                                                            if this
                                                                .settings_ui
                                                                .usage_hovered_trend_day
                                                                != Some(d_idx)
                                                            {
                                                                this.settings_ui
                                                                    .usage_hovered_trend_day =
                                                                    Some(d_idx);
                                                                cx.notify();
                                                            }
                                                        } else if this
                                                            .settings_ui
                                                            .usage_hovered_trend_day
                                                            == Some(d_idx)
                                                        {
                                                            this.settings_ui
                                                                .usage_hovered_trend_day = None;
                                                            cx.notify();
                                                        }
                                                    },
                                                ))
                                        })),
                                ),
                        ),
                )
                // Width-adaptive X-axis date ticks (always includes first and last dates)
                .child(
                    div()
                        .w_full()
                        .pl(px(54.))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .children(x_ticks.into_iter().map(|tick_idx| {
                            let lbl = chart
                                .day_labels
                                .get(tick_idx)
                                .cloned()
                                .unwrap_or_default();
                            div()
                                .text_size(px(10.5))
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .font_features(crate::theme::tabular_nums())
                                .text_color(rgba(c.foreground_subtlest))
                                .child(lbl)
                        })),
                ),
        )
    }

    fn render_usage_donut_card(
        &self,
        snap: &UsageStatsSnapshot,
        is_zh: bool,
        c: &ThemeColors,
    ) -> Div {
        let slices: Vec<UsageModelSlice> = snap.donut_slices.clone();
        let palette = c.usage_chart_palette;
        let empty_ring_col: Hsla = rgba(c.card_user_bg).into();
        let (center_num, center_unit) =
            format_compact_token_parts(snap.kpis.total_tokens, is_zh);
        let slices_for_canvas = slices.clone();

        // centered beside the model breakdown legend (`<= 6` slices, tail merged into "Other").
        card(c).child(
            div()
                .p(px(16.))
                .v_flex()
                .gap(px(12.))
                .child(
                    div()
                        .v_flex()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(self.ui_text(14.))
                                .font_semibold()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr("模型消耗占比", "Model Usage Share")),
                        )
                        .child(
                            div()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.muted_foreground))
                                .child(self.tr(
                                    "最多展示前 5 个主力模型并将长尾归并为“其他模型”（上限 6 个扇区）。",
                                    "Top 5 models with long-tail models merged into Other (max 6 ring slices).",
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(20.))
                        // Left 50%: 256px high, max 288px wide annular Donut Ring + center total
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(220.))
                                .h_flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .max_w(px(288.))
                                        .h(px(256.))
                                        .child(
                                            gpui::canvas(
                                                move |_, _, _| {},
                                                move |bounds, _, window, _| {
                                                    let cx_p = f32::from(bounds.origin.x)
                                                        + f32::from(bounds.size.width) * 0.5;
                                                    let cy_p = f32::from(bounds.origin.y)
                                                        + f32::from(bounds.size.height) * 0.5;
                                                    let outer_r = (f32::from(bounds.size.width)
                                                        .min(f32::from(bounds.size.height))
                                                        * 0.43)
                                                        .max(24.0);
                                                    let inner_r = outer_r * 0.62;
                                                    let center = point(px(cx_p), px(cy_p));

                                                    if slices_for_canvas.is_empty() {
                                                        if let Some(p) = build_annular_sector_path(
                                                            center,
                                                            outer_r,
                                                            inner_r,
                                                            0.0,
                                                            std::f32::consts::TAU,
                                                        ) {
                                                            window.paint_path(p, empty_ring_col);
                                                        }
                                                        return;
                                                    }

                                                    let gap_rad = if slices_for_canvas.len() > 1 {
                                                        0.022_f32
                                                    } else {
                                                        0.0
                                                    };
                                                    let mut cursor =
                                                        -std::f32::consts::FRAC_PI_2;
                                                    for sl in &slices_for_canvas {
                                                        let sweep = (sl.share_ratio.clamp(0.0, 1.0)
                                                            * std::f32::consts::TAU)
                                                            .max(0.035);
                                                        let start = cursor + gap_rad * 0.5;
                                                        let end = (cursor + sweep - gap_rad * 0.5)
                                                            .max(start + 0.01);
                                                        let col = Hsla::from(rgb(
                                                            palette[sl.palette_idx % palette.len()],
                                                        ));
                                                        if let Some(p) = build_annular_sector_path(
                                                            center, outer_r, inner_r, start, end,
                                                        ) {
                                                            window.paint_path(p, col);
                                                        }
                                                        cursor += sweep;
                                                    }
                                                },
                                            )
                                            .size_full(),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .v_flex()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(18.))
                                                        .font_semibold()
                                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                                        .font_features(crate::theme::tabular_nums())
                                                        .text_color(rgb(c.text_primary))
                                                        .child(center_num),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .font_family(crate::theme::UI_FONT_FAMILY)
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(center_unit),
                                                ),
                                        ),
                                ),
                        )
                        // Right 50%: Vertically centered model breakdown list
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(240.))
                                .v_flex()
                                .justify_center()
                                .gap(px(8.))
                                .when(slices.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .text_size(self.ui_text(12.5))
                                            .text_color(rgba(c.muted_foreground))
                                            .child(self.tr(
                                                "暂无模型 Token 记录，发起一次对话后将自动生成分布。",
                                                "No model token records yet. Start a thread to populate usage share.",
                                            )),
                                    )
                                })
                                .children(slices.into_iter().map(|sl| {
                                    let hex = palette[sl.palette_idx % palette.len()];
                                    let (m_num, m_unit) =
                                        format_compact_token_parts(sl.tokens, is_zh);
                                    let pct = (sl.share_ratio * 100.0).clamp(0.0, 100.0);
                                    div()
                                        .w_full()
                                        .rounded(px(8.))
                                        .bg(rgba(c.card_user_bg))
                                        .px(px(12.))
                                        .py(px(8.))
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    div()
                                                        .w(px(9.))
                                                        .h(px(9.))
                                                        .flex_shrink_0()
                                                        .rounded_full()
                                                        .bg(rgb(hex)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.5))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .truncate()
                                                        .child(sl.label),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_baseline()
                                                .flex_shrink_0()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_baseline()
                                                        .gap(px(3.))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.))
                                                                .font_family(
                                                                    crate::theme::MONO_FONT_FAMILY,
                                                                )
                                                                .font_features(
                                                                    crate::theme::tabular_nums(),
                                                                )
                                                                .text_color(rgb(c.text_primary))
                                                                .child(m_num),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .font_family(
                                                                    crate::theme::UI_FONT_FAMILY,
                                                                )
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                                .child(m_unit),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(46.))
                                                        .text_right()
                                                        .text_size(px(11.5))
                                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                                        .font_features(crate::theme::tabular_nums())
                                                        .text_color(rgba(c.muted_foreground))
                                                        .child(format!("{pct:.1}%")),
                                                ),
                                        )
                                })),
                        ),
                ),
        )
    }
}
