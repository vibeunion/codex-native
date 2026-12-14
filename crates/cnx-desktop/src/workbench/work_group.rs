use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkGroupCluster {
    pub group_key: String,
    pub head_window_idx: usize,
    pub end_window_idx: usize,
    pub step_count: usize,
    pub tool_count: usize,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorkGroupMembership {
    Head(WorkGroupCluster),
    Member {
        head_window_idx: usize,
        group_key: String,
    },
}

pub(crate) fn work_group_key(session_id: &str, anchor_msg_id: &str) -> String {
    format!(
        "work-group:{}:{session_id}:{anchor_msg_id}",
        session_id.len()
    )
}

pub(crate) fn format_worked_summary_label(
    duration_ms: Option<u64>,
    step_count: usize,
    chinese: bool,
) -> String {
    let steps = step_count.max(1);
    if chinese {
        match duration_ms {
            Some(ms) if ms > 0 => {
                let dur = format_reasoning_duration(Some(ms), true);
                format!("已工作 {dur} · {steps} 个步骤")
            }
            _ => format!("已完成 {steps} 个步骤"),
        }
    } else {
        let step_word = if steps == 1 { "step" } else { "steps" };
        match duration_ms {
            Some(ms) if ms > 0 => {
                let dur = format_reasoning_duration(Some(ms), false);
                format!("Worked for {dur} · {steps} {step_word}")
            }
            _ => format!("Completed {steps} {step_word}"),
        }
    }
}

pub(crate) fn compute_work_groups(
    session_id: &str,
    all_visible: &[&cnx_runtime::Message],
    window_start: usize,
    window_end: usize,
    completed_tool_ids: &std::collections::HashSet<String>,
    session_executing: bool,
) -> std::collections::HashMap<usize, WorkGroupMembership> {
    let mut out = std::collections::HashMap::new();
    if window_start >= window_end || all_visible.is_empty() {
        return out;
    }
    let total = all_visible.len();
    let mut idx = 0usize;
    while idx < total {
        if !transcript_message_is_work(all_visible[idx]) {
            idx += 1;
            continue;
        }
        let g_start = idx;
        while idx + 1 < total && transcript_message_is_work(all_visible[idx + 1]) {
            idx += 1;
        }
        let g_end = idx;
        idx += 1;

        if g_end < window_start || g_start >= window_end || g_end == g_start {
            continue;
        }

        let mut has_error = false;
        let mut step_count = 0usize;
        let mut tool_count = 0usize;
        let mut seen_call_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut min_ts: Option<i64> = None;
        let mut max_ts: Option<i64> = None;
        let mut reasoning_sum_ms: u64 = 0;

        for msg in &all_visible[g_start..=g_end] {
            if msg.timestamp > 0 {
                min_ts = Some(min_ts.map_or(msg.timestamp, |cur| cur.min(msg.timestamp)));
                max_ts = Some(max_ts.map_or(msg.timestamp, |cur| cur.max(msg.timestamp)));
            }
            if let Some(d) = msg.reasoning_duration_ms {
                reasoning_sum_ms = reasoning_sum_ms.saturating_add(d);
            }
            if let Some(tr) = msg.tool_result.as_ref() {
                if tr.is_error {
                    has_error = true;
                    break;
                }
                if !seen_call_ids.contains(tr.tool_call_id.as_str()) {
                    step_count += 1;
                    tool_count += 1;
                }
            } else if let Some(calls) = msg.tool_calls.as_ref().filter(|c| !c.is_empty()) {
                if msg.reasoning.as_ref().is_some_and(|r| !r.trim().is_empty()) {
                    step_count += 1;
                }
                step_count += calls.len();
                tool_count += calls.len();
                for call in calls {
                    seen_call_ids.insert(call.id.as_str());
                }
            } else if msg.reasoning.as_ref().is_some_and(|r| !r.trim().is_empty()) {
                step_count += 1;
            }
        }

        if has_error {
            continue;
        }

        let all_calls_completed = seen_call_ids
            .iter()
            .all(|cid| completed_tool_ids.contains(*cid));
        let followed_by_non_work = g_end + 1 < total;
        let finished_tail = !session_executing && all_calls_completed && tool_count > 0;
        if !(followed_by_non_work && (all_calls_completed || !session_executing) || finished_tail) {
            continue;
        }

        let span_ms = min_ts
            .zip(max_ts)
            .map(|(a, b)| b.saturating_sub(a).max(0) as u64)
            .unwrap_or(0);
        let raw_ms = span_ms.max(reasoning_sum_ms);
        let duration_ms = (raw_ms > 0).then_some(raw_ms);

        let vis_start = g_start.max(window_start);
        let vis_end = g_end.min(window_end - 1);
        let head_window_idx = vis_start - window_start;
        let end_window_idx = vis_end - window_start;
        let group_key = work_group_key(session_id, &all_visible[g_start].id);

        out.insert(
            head_window_idx,
            WorkGroupMembership::Head(WorkGroupCluster {
                group_key: group_key.clone(),
                head_window_idx,
                end_window_idx,
                step_count: step_count.max(1),
                tool_count,
                duration_ms,
            }),
        );
        for w_idx in (head_window_idx + 1)..=end_window_idx {
            out.insert(
                w_idx,
                WorkGroupMembership::Member {
                    head_window_idx,
                    group_key: group_key.clone(),
                },
            );
        }
    }
    out
}

impl PiDesktopApp {
    pub(super) fn work_group_summary_bar(
        &self,
        cluster: &WorkGroupCluster,
        expanded: bool,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let label = format_worked_summary_label(cluster.duration_ms, cluster.step_count, is_zh);
        let group_key = cluster.group_key.clone();
        let hover_group: SharedString =
            format!("work-group-hover-{}", cluster.head_window_idx).into();
        let (_, chevron_radians) = disclosure_motion(
            DisclosureMotionOptions {
                id: format!("{group_key}:chevron").into(),
                revealed: true,
                expanded,
                reduced_motion: self.preferences.reduced_motion,
                duration_ms: 150,
                ease: [0.4, 0., 0.2, 1.],
            },
            window,
            cx,
        );
        let muted = rgba(c.foreground_subtlest);
        let subtle = rgba(c.foreground_subtle);

        div()
            .id(ElementId::Name(
                format!("wg-toggle-{}", cluster.group_key).into(),
            ))
            .group(hover_group.clone())
            .role(gpui::Role::Button)
            .aria_expanded(expanded)
            .aria_label(label.clone())
            .w_full()
            .min_w_0()
            .py(px(2.))
            .h_flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .rounded(px(8.))
            .text_size(self.ui_text(13.5))
            .text_color(subtle)
            .hover(|s| s.text_color(rgb(c.text_primary)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_tool_expansion(&group_key);
                this.notify_transcript(cx);
            }))
            .child(
                Icon::new(Glyph::Sparkles)
                    .size(px(15.))
                    .flex_shrink_0()
                    .text_color(muted),
            )
            .child(div().min_w_0().truncate().font_medium().child(label))
            .child(
                Icon::new(Glyph::ChevronRight)
                    .size(px(15.))
                    .flex_shrink_0()
                    .text_color(muted)
                    .rotate(gpui::radians(chevron_radians)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_work_groups, format_worked_summary_label, WorkGroupMembership};

    #[test]
    fn groups_finished_work_cluster_and_formats_bilingual_labels() {
        let mut u = cnx_runtime::Message::user("Inspect repo");
        u.id = "u1".into();
        u.timestamp = 1_000;

        let mut call1 = cnx_runtime::Message::assistant("");
        call1.id = "c1".into();
        call1.timestamp = 2_000;
        call1.reasoning = Some("Checking Cargo.toml".into());
        call1.reasoning_duration_ms = Some(1_500);
        call1.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "tc-1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({"path": "Cargo.toml"}),
        }]);

        let mut res1 = cnx_runtime::Message::tool_result("tc-1", "read_file", "[workspace]", false);
        res1.id = "r1".into();
        res1.timestamp = 5_000;

        let mut call2 = cnx_runtime::Message::assistant("");
        call2.id = "c2".into();
        call2.timestamp = 6_000;
        call2.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "tc-2".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "cargo test"}),
        }]);

        let mut res2 = cnx_runtime::Message::tool_result("tc-2", "bash", "test result: ok", false);
        res2.id = "r2".into();
        res2.timestamp = 14_000;

        let mut reply = cnx_runtime::Message::assistant("All tests pass.");
        reply.id = "a1".into();
        reply.timestamp = 15_000;

        let all = vec![&u, &call1, &res1, &call2, &res2, &reply];
        let completed: std::collections::HashSet<String> = ["tc-1".to_string(), "tc-2".to_string()]
            .into_iter()
            .collect();

        let map = compute_work_groups("sess-1", &all, 0, all.len(), &completed, false);
        assert_eq!(map.len(), 4);
        match map.get(&1) {
            Some(WorkGroupMembership::Head(cluster)) => {
                assert_eq!(cluster.head_window_idx, 1);
                assert_eq!(cluster.end_window_idx, 4);
                assert_eq!(cluster.step_count, 3); // 1 reasoning + 2 tool calls
                assert_eq!(cluster.tool_count, 2);
                assert_eq!(cluster.duration_ms, Some(12_000));
                assert_eq!(
                    format_worked_summary_label(cluster.duration_ms, cluster.step_count, false),
                    "Worked for 12s · 3 steps"
                );
                assert_eq!(
                    format_worked_summary_label(cluster.duration_ms, cluster.step_count, true),
                    "已工作 12 秒 · 3 个步骤"
                );
            }
            other => panic!("expected Head at index 1, got {other:?}"),
        }
        assert!(matches!(
            map.get(&2),
            Some(WorkGroupMembership::Member {
                head_window_idx: 1,
                ..
            })
        ));
        assert!(matches!(
            map.get(&4),
            Some(WorkGroupMembership::Member {
                head_window_idx: 1,
                ..
            })
        ));
    }

    #[test]
    fn skips_collapsing_when_cluster_has_error_or_is_streaming_tail() {
        let u = cnx_runtime::Message::user("Run broken command");
        let mut call = cnx_runtime::Message::assistant("");
        call.id = "c1".into();
        call.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "tc-err".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "false"}),
        }]);
        let res_err = cnx_runtime::Message::tool_result("tc-err", "bash", "exit 1", true);
        let reply = cnx_runtime::Message::assistant("Command failed.");
        let completed: std::collections::HashSet<String> =
            ["tc-err".to_string()].into_iter().collect();

        let err_all = vec![&u, &call, &res_err, &reply];
        assert!(compute_work_groups("s", &err_all, 0, err_all.len(), &completed, false).is_empty());

        let res_ok = cnx_runtime::Message::tool_result("tc-err", "bash", "ok", false);
        let streaming_tail = vec![&u, &call, &res_ok];
        assert!(compute_work_groups(
            "s",
            &streaming_tail,
            0,
            streaming_tail.len(),
            &completed,
            true
        )
        .is_empty());
        assert_eq!(
            compute_work_groups(
                "s",
                &streaming_tail,
                0,
                streaming_tail.len(),
                &completed,
                false
            )
            .len(),
            2
        );
    }
}
