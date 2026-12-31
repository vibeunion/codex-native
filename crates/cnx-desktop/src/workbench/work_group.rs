use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkSubClusterKind {
    Explore,
    Changes,
    Terminal,
    Desktop,
}

impl WorkSubClusterKind {
    pub(crate) const fn bit(self) -> u8 {
        match self {
            Self::Explore => 1 << 0,
            Self::Changes => 1 << 1,
            Self::Terminal => 1 << 2,
            Self::Desktop => 1 << 3,
        }
    }

    pub(crate) const fn slug(self) -> &'static str {
        match self {
            Self::Explore => "explore",
            Self::Changes => "changes",
            Self::Terminal => "terminal",
            Self::Desktop => "desktop",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkStageTag {
    CheckIssues,
    CloneRepo,
    AnalyzeCode,
    EditChanges,
    UploadAssets,
    SubmitExternal,
    VerifyResult,
    RunCommands,
    GuiControl,
}

impl WorkStageTag {
    pub(crate) const fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::CheckIssues, true) => "查重检索",
            (Self::CheckIssues, false) => "Check issues",
            (Self::CloneRepo, true) => "克隆仓库",
            (Self::CloneRepo, false) => "Clone repo",
            (Self::AnalyzeCode, true) => "分析代码",
            (Self::AnalyzeCode, false) => "Analyze code",
            (Self::EditChanges, true) => "编辑变更",
            (Self::EditChanges, false) => "Edit files",
            (Self::UploadAssets, true) => "上传附件",
            (Self::UploadAssets, false) => "Upload assets",
            (Self::SubmitExternal, true) => "提交外发",
            (Self::SubmitExternal, false) => "Submit",
            (Self::VerifyResult, true) => "验证自检",
            (Self::VerifyResult, false) => "Verify",
            (Self::RunCommands, true) => "执行命令",
            (Self::RunCommands, false) => "Run commands",
            (Self::GuiControl, true) => "界面操控",
            (Self::GuiControl, false) => "GUI control",
        }
    }
}

pub(crate) fn infer_work_stage_tag(tool_name: &str, arguments: &serde_json::Value) -> WorkStageTag {
    let lower = tool_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "write_file" | "write" | "edit_file" | "edit" | "apply_patch" | "office" => {
            WorkStageTag::EditChanges
        }
        "desktop" | "browser" | "computer_use" | "render_nsh_ui" => WorkStageTag::GuiControl,
        "bash" | "exec_command" | "execute" | "shell" => {
            let cmd = cnx_runtime::extract_command_display_string(arguments).unwrap_or_default();
            let cmd_lc = cmd.to_ascii_lowercase();
            if cmd_lc.contains("git clone") {
                WorkStageTag::CloneRepo
            } else if cnx_runtime::detect_outbound_submission_command(&cmd)
                .is_some_and(|p| p.kind == cnx_runtime::OutboundSubmissionKind::AssetUpload)
                || cmd.contains(" -F ")
                || cmd_lc.contains("--upload-file")
            {
                WorkStageTag::UploadAssets
            } else if cnx_runtime::detect_outbound_submission_command(&cmd).is_some() {
                WorkStageTag::SubmitExternal
            } else if cmd_lc.contains("/issues")
                || cmd_lc.contains("gh issue list")
                || cmd_lc.contains("gh issue search")
                || cmd_lc.contains("gh pr list")
            {
                WorkStageTag::CheckIssues
            } else if cmd_lc.contains("cargo test")
                || cmd_lc.contains("cargo check")
                || cmd_lc.contains("cargo clippy")
                || cmd_lc.contains("pytest")
                || cmd_lc.contains("npm test")
                || cmd_lc.contains("bun test")
                || cmd_lc.contains("vitest")
            {
                WorkStageTag::VerifyResult
            } else {
                WorkStageTag::RunCommands
            }
        }
        _ => WorkStageTag::AnalyzeCode,
    }
}

pub(crate) fn work_group_bucket_key(group_key: &str, kind: WorkSubClusterKind) -> String {
    format!("{group_key}:bucket:{}", kind.slug())
}

pub(crate) fn message_bucket_mask(msg: &cnx_runtime::Message) -> u8 {
    let mut mask = 0u8;
    if let Some(tr) = msg.tool_result.as_ref() {
        let (b, _) = classify_tool_call_semantic(&tr.name, &serde_json::Value::Null);
        mask |= b.bit();
    }
    if let Some(calls) = msg.tool_calls.as_ref() {
        for call in calls {
            let (b, _) = classify_tool_call_semantic(&call.name, &call.arguments);
            mask |= b.bit();
        }
    }
    if mask == 0 && msg.reasoning.as_ref().is_some_and(|r| !r.trim().is_empty()) {
        mask |= WorkSubClusterKind::Explore.bit();
    }
    mask
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkGroupCluster {
    pub group_key: String,
    pub head_window_idx: usize,
    pub end_window_idx: usize,
    pub step_count: usize,
    pub tool_count: usize,
    pub error_count: usize,
    pub first_error_message_id: Option<String>,
    pub duration_ms: Option<u64>,
    pub explore_count: usize,
    pub change_count: usize,
    pub terminal_count: usize,
    pub desktop_count: usize,
    pub first_changed_file: Option<String>,
    pub stages: Vec<WorkStageTag>,
    pub is_live_prefix: bool,
}

pub(crate) fn classify_tool_call_semantic(
    tool_name: &str,
    arguments: &serde_json::Value,
) -> (WorkSubClusterKind, Option<String>) {
    let lower = tool_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "write_file" | "edit_file" => {
            let path = arguments
                .get("path")
                .or_else(|| arguments.get("file"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            (WorkSubClusterKind::Changes, path)
        }
        "apply_patch" => {
            let first_path = arguments
                .get("patch")
                .or_else(|| arguments.get("command"))
                .and_then(|v| v.as_str())
                .and_then(|raw| cnx_runtime::extract_patch_paths(raw).into_iter().next());
            (WorkSubClusterKind::Changes, first_path)
        }
        "bash" | "exec_command" | "shell" => (WorkSubClusterKind::Terminal, None),
        "desktop" | "browser" | "computer_use" | "render_nsh_ui" => {
            (WorkSubClusterKind::Desktop, None)
        }
        _ => (WorkSubClusterKind::Explore, None),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorkGroupMembership {
    Head {
        cluster: WorkGroupCluster,
        bucket_mask: u8,
        is_error_row: bool,
    },
    Member {
        head_window_idx: usize,
        group_key: String,
        bucket_mask: u8,
        is_error_row: bool,
    },
}

pub(crate) fn work_group_key(session_id: &str, anchor_msg_id: &str) -> String {
    format!(
        "work-group:{}:{session_id}:{anchor_msg_id}",
        session_id.len()
    )
}

#[cfg(test)]
pub(crate) fn format_worked_summary_label(
    duration_ms: Option<u64>,
    step_count: usize,
    chinese: bool,
) -> String {
    format_stage_group_summary_label(duration_ms, step_count, false, chinese)
}

pub(crate) fn format_stage_group_summary_label(
    duration_ms: Option<u64>,
    step_count: usize,
    is_live_prefix: bool,
    chinese: bool,
) -> String {
    let steps = step_count.max(1);
    let dur_opt = transcript_ux::format_optional_reasoning_duration(duration_ms, chinese);
    if chinese {
        if is_live_prefix {
            match dur_opt {
                Some(dur) => format!("正在处理任务 · 已执行 {steps} 步 · 用时 {dur}"),
                None => format!("正在处理任务 · 已执行 {steps} 步"),
            }
        } else {
            match dur_opt {
                Some(dur) => format!("执行过程 · {steps} 个步骤（耗时 {dur}）"),
                None => format!("执行过程 · {steps} 个步骤"),
            }
        }
    } else {
        let step_word = if steps == 1 { "step" } else { "steps" };
        if is_live_prefix {
            match dur_opt {
                Some(dur) => format!("Working on task · {steps} {step_word} · {dur}"),
                None => format!("Working on task · {steps} {step_word}"),
            }
        } else {
            match dur_opt {
                Some(dur) => format!("Execution stages · {steps} {step_word} ({dur})"),
                None => format!("Execution stages · {steps} {step_word}"),
            }
        }
    }
}

fn push_stage_dedup(stages: &mut Vec<WorkStageTag>, tag: WorkStageTag) {
    if stages.last().copied() != Some(tag) && stages.len() < 6 {
        stages.push(tag);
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
        let raw_end = idx;
        idx += 1;

        let followed_by_non_work = raw_end + 1 < total;
        let mut is_live_prefix = false;
        let g_end = if session_executing && !followed_by_non_work {
            // During a long running turn (>= 5 work items), fold completed prefix steps
            // while keeping the latest 2 tail messages unpacked and live on screen.
            if raw_end.saturating_sub(g_start) < 4 {
                continue;
            }
            let mut candidate_end = raw_end - 2;
            if let Some(calls) = all_visible[candidate_end]
                .tool_calls
                .as_ref()
                .filter(|c| !c.is_empty())
            {
                let has_pending_or_split = calls.iter().any(|c| {
                    !completed_tool_ids.contains(c.id.as_str())
                        || all_visible[candidate_end + 1..].iter().any(|m| {
                            m.tool_result
                                .as_ref()
                                .is_some_and(|tr| tr.tool_call_id == c.id)
                        })
                });
                if has_pending_or_split {
                    if candidate_end == g_start {
                        continue;
                    }
                    candidate_end -= 1;
                }
            }
            if candidate_end <= g_start {
                continue;
            }
            is_live_prefix = true;
            candidate_end
        } else {
            raw_end
        };

        let single_completed_before_reply =
            g_end == g_start && followed_by_non_work && !session_executing;
        if g_end < window_start
            || g_start >= window_end
            || (g_end == g_start && !single_completed_before_reply)
        {
            continue;
        }

        let mut error_count = 0usize;
        let mut first_error_message_id: Option<String> = None;
        let mut step_count = 0usize;
        let mut tool_count = 0usize;
        let mut explore_count = 0usize;
        let mut change_count = 0usize;
        let mut terminal_count = 0usize;
        let mut desktop_count = 0usize;
        let mut first_changed_file: Option<String> = None;
        let mut stages: Vec<WorkStageTag> = Vec::new();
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
                if tr.is_error || transcript_ux::looks_like_unflagged_tool_error(&tr.output) {
                    error_count += 1;
                    if first_error_message_id.is_none() {
                        first_error_message_id = Some(msg.id.clone());
                    }
                }
                if !seen_call_ids.contains(tr.tool_call_id.as_str()) {
                    step_count += 1;
                    tool_count += 1;
                    let (bucket, _) =
                        classify_tool_call_semantic(&tr.name, &serde_json::Value::Null);
                    push_stage_dedup(
                        &mut stages,
                        infer_work_stage_tag(&tr.name, &serde_json::Value::Null),
                    );
                    match bucket {
                        WorkSubClusterKind::Explore => explore_count += 1,
                        WorkSubClusterKind::Changes => change_count += 1,
                        WorkSubClusterKind::Terminal => terminal_count += 1,
                        WorkSubClusterKind::Desktop => desktop_count += 1,
                    }
                }
            } else if let Some(calls) = msg.tool_calls.as_ref().filter(|c| !c.is_empty()) {
                if msg.reasoning.as_ref().is_some_and(|r| !r.trim().is_empty()) {
                    step_count += 1;
                }
                step_count += calls.len();
                tool_count += calls.len();
                for call in calls {
                    seen_call_ids.insert(call.id.as_str());
                    let (bucket, maybe_path) =
                        classify_tool_call_semantic(&call.name, &call.arguments);
                    push_stage_dedup(
                        &mut stages,
                        infer_work_stage_tag(&call.name, &call.arguments),
                    );
                    match bucket {
                        WorkSubClusterKind::Explore => explore_count += 1,
                        WorkSubClusterKind::Changes => {
                            change_count += 1;
                            if first_changed_file.is_none() {
                                first_changed_file = maybe_path;
                            }
                        }
                        WorkSubClusterKind::Terminal => terminal_count += 1,
                        WorkSubClusterKind::Desktop => desktop_count += 1,
                    }
                }
            } else if msg.reasoning.as_ref().is_some_and(|r| !r.trim().is_empty()) {
                step_count += 1;
            }
        }

        let all_calls_completed = seen_call_ids
            .iter()
            .all(|cid| completed_tool_ids.contains(*cid));
        let finished_tail = !session_executing && all_calls_completed && tool_count > 0;
        if !is_live_prefix
            && !(followed_by_non_work && (all_calls_completed || !session_executing)
                || finished_tail)
        {
            continue;
        }
        // Completed execution steps (including single-step failures) fold into the stage group by default
        // so formal assistant replies remain unobstructed unless the user expands the process bar.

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

        let head_msg = all_visible[window_start + head_window_idx];
        let head_mask = message_bucket_mask(head_msg);
        let head_is_err = head_msg.tool_result.as_ref().is_some_and(|tr| {
            tr.is_error || transcript_ux::looks_like_unflagged_tool_error(&tr.output)
        });
        out.insert(
            head_window_idx,
            WorkGroupMembership::Head {
                cluster: WorkGroupCluster {
                    group_key: group_key.clone(),
                    head_window_idx,
                    end_window_idx,
                    step_count: step_count.max(1),
                    tool_count,
                    error_count,
                    first_error_message_id,
                    duration_ms,
                    explore_count,
                    change_count,
                    terminal_count,
                    desktop_count,
                    first_changed_file,
                    stages,
                    is_live_prefix,
                },
                bucket_mask: head_mask,
                is_error_row: head_is_err,
            },
        );
        for w_idx in (head_window_idx + 1)..=end_window_idx {
            let member_msg = all_visible[window_start + w_idx];
            let m_mask = message_bucket_mask(member_msg);
            let m_is_err = member_msg.tool_result.as_ref().is_some_and(|tr| {
                tr.is_error || transcript_ux::looks_like_unflagged_tool_error(&tr.output)
            });
            out.insert(
                w_idx,
                WorkGroupMembership::Member {
                    head_window_idx,
                    group_key: group_key.clone(),
                    bucket_mask: m_mask,
                    is_error_row: m_is_err,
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
        let label = format_stage_group_summary_label(
            cluster.duration_ms,
            cluster.step_count,
            cluster.is_live_prefix,
            is_zh,
        );
        let group_key = cluster.group_key.clone();
        let group_key_toggle = cluster.group_key.clone();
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
        let first_changed = cluster.first_changed_file.clone();

        let explore_bkey = work_group_bucket_key(&cluster.group_key, WorkSubClusterKind::Explore);
        let terminal_bkey = work_group_bucket_key(&cluster.group_key, WorkSubClusterKind::Terminal);
        let desktop_bkey = work_group_bucket_key(&cluster.group_key, WorkSubClusterKind::Desktop);
        let explore_active = self.transcript_ui.expanded_tools.contains(&explore_bkey);
        let terminal_active = self.transcript_ui.expanded_tools.contains(&terminal_bkey);
        let desktop_active = self.transcript_ui.expanded_tools.contains(&desktop_bkey);
        let details_open = expanded || explore_active || terminal_active || desktop_active;

        let stage_trail = if details_open && !cluster.stages.is_empty() {
            let joined = cluster
                .stages
                .iter()
                .map(|st| st.label(is_zh))
                .collect::<Vec<_>>()
                .join(" → ");
            Some(joined)
        } else {
            None
        };

        let denom = (cluster.explore_count
            + cluster.change_count
            + cluster.terminal_count
            + cluster.desktop_count)
            .max(1) as f32;
        let exp_frac = (cluster.explore_count as f32 / denom).max(0.0);
        let chg_frac = (cluster.change_count as f32 / denom).max(0.0);
        let trm_frac = (cluster.terminal_count as f32 / denom).max(0.0);
        let dsk_frac = (cluster.desktop_count as f32 / denom).max(0.0);
        let group_key_hint_toggle = cluster.group_key.clone();
        let collapsed_retry_hint = (!details_open && cluster.error_count > 0).then(|| {
            if is_zh {
                format!("含 {} 次自动重试", cluster.error_count)
            } else {
                format!("{} auto-retried", cluster.error_count)
            }
        });
        let expand_affordance_lbl = self.tr("查看执行详情", "View details");

        div()
            .w_full()
            .min_w_0()
            .px(px(10.))
            .py(px(if details_open { 7. } else { 5.5 }))
            .rounded(px(9.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgba(c.card_user_bg))
            .v_flex()
            .gap(px(5.))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(ElementId::Name(
                                format!("wg-toggle-{}", cluster.group_key).into(),
                            ))
                            .group(hover_group)
                            .role(gpui::Role::Button)
                            .aria_expanded(expanded)
                            .aria_label(label.clone())
                            .min_w_0()
                            .flex_1()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .rounded(px(6.))
                            .text_size(self.ui_text(12.5))
                            .text_color(rgb(c.text_primary))
                            .hover(|s| s.text_color(rgb(c.link)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_tool_expansion(&group_key_toggle);
                                this.notify_transcript(cx);
                            }))
                            .child(
                                Icon::new(Glyph::Sparkles)
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .text_color(if cluster.is_live_prefix {
                                        rgb(c.workflow_active)
                                    } else {
                                        muted
                                    }),
                            )
                            .child(div().min_w_0().truncate().font_medium().child(label))
                            .child(
                                Icon::new(Glyph::ChevronRight)
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .text_color(muted)
                                    .rotate(gpui::radians(chevron_radians)),
                            ),
                    )
                    .when(!details_open, |hdr| {
                        hdr.child(
                            div()
                                .id(ElementId::Name(
                                    format!("wg-hint-toggle-{}", cluster.group_key).into(),
                                ))
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .cursor_pointer()
                                .text_size(self.ui_text(11.5))
                                .text_color(muted)
                                .hover(|s| s.text_color(rgb(c.link)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_tool_expansion(&group_key_hint_toggle);
                                    this.notify_transcript(cx);
                                }))
                                .when_some(collapsed_retry_hint, |row, retry_txt| {
                                    row.child(div().text_color(subtle).child(retry_txt))
                                        .child(div().text_color(muted).child("·"))
                                })
                                .child(expand_affordance_lbl),
                        )
                    })
                    .when(details_open, |hdr| {
                        hdr.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.))
                                .when_some(
                                    cluster
                                        .first_error_message_id
                                        .clone()
                                        .filter(|_| cluster.error_count > 0),
                                    |row, err_mid| {
                                        let txt = if is_zh {
                                            format!("失败 {} 处 · 定位", cluster.error_count)
                                        } else {
                                            format!("{} failed · Jump", cluster.error_count)
                                        };
                                        let gkey_err = cluster.group_key.clone();
                                        row.child(
                                            Button::new(format!(
                                                "wg-err-jump-{}",
                                                cluster.group_key
                                            ))
                                            .ghost()
                                            .xsmall()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgba(c.destructive_border))
                                            .bg(rgba(c.destructive_surface))
                                            .tooltip(self.tr(
                                                "点击定位到该阶段中的失败步骤",
                                                "Jump directly to the failed step in this stage",
                                            ))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(11.))
                                                    .font_medium()
                                                    .text_color(rgb(c.workflow_error))
                                                    .child(txt),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.transcript_ui
                                                    .expanded_tools
                                                    .insert(gkey_err.clone());
                                                this.scroll_to_message_id(&err_mid, cx);
                                            })),
                                        )
                                    },
                                )
                                .when(cluster.explore_count > 0, |row| {
                                    let txt = if is_zh {
                                        format!("检索 {}", cluster.explore_count)
                                    } else {
                                        format!("Explore {}", cluster.explore_count)
                                    };
                                    let bkey = explore_bkey.clone();
                                    row.child(
                                        Button::new(format!(
                                            "wg-bucket-explore-{}",
                                            cluster.group_key
                                        ))
                                        .ghost()
                                        .xsmall()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .selected(explore_active)
                                        .tooltip(self.tr(
                                            "点击仅展开代码/文档检索步骤",
                                            "Expand only Explore steps in place",
                                        ))
                                        .child(
                                            div()
                                                .text_size(self.ui_text(11.))
                                                .text_color(subtle)
                                                .child(txt),
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_tool_expansion(&bkey);
                                                this.notify_transcript(cx);
                                            }),
                                        ),
                                    )
                                })
                                .when(cluster.change_count > 0, |row| {
                                    let txt = if is_zh {
                                        format!("变更 {} ↗", cluster.change_count)
                                    } else {
                                        format!("Changes {} ↗", cluster.change_count)
                                    };
                                    row.child(
                                        Button::new(format!("wg-diff-jump-{}", cluster.group_key))
                                            .ghost()
                                            .xsmall()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .tooltip(self.tr(
                                                "点击直跳右侧 Diff 代码审阅面板",
                                                "Open changed file in Code Review Diff pane",
                                            ))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(11.))
                                                    .text_color(rgb(c.accent_green))
                                                    .child(txt),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.overlay_ui.right_panel_tab =
                                                    RightPanelTab::Diff;
                                                if let Some(ref rel) = first_changed {
                                                    this.open_review_file(rel.clone(), window, cx);
                                                } else {
                                                    this.review_ui.review_visible = true;
                                                    this.refresh_review(cx);
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                })
                                .when(cluster.terminal_count > 0, |row| {
                                    let txt = if is_zh {
                                        format!("命令 {}", cluster.terminal_count)
                                    } else {
                                        format!("Commands {}", cluster.terminal_count)
                                    };
                                    let bkey = terminal_bkey.clone();
                                    row.child(
                                        Button::new(format!(
                                            "wg-bucket-term-{}",
                                            cluster.group_key
                                        ))
                                        .ghost()
                                        .xsmall()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .selected(terminal_active)
                                        .tooltip(self.tr(
                                            "点击仅展开终端命令执行步骤",
                                            "Expand only Command steps in place",
                                        ))
                                        .child(
                                            div()
                                                .text_size(self.ui_text(11.))
                                                .text_color(subtle)
                                                .child(txt),
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_tool_expansion(&bkey);
                                                this.notify_transcript(cx);
                                            }),
                                        ),
                                    )
                                })
                                .when(cluster.desktop_count > 0, |row| {
                                    let txt = if is_zh {
                                        format!("界面 {}", cluster.desktop_count)
                                    } else {
                                        format!("GUI {}", cluster.desktop_count)
                                    };
                                    let bkey = desktop_bkey.clone();
                                    row.child(
                                        Button::new(format!(
                                            "wg-bucket-desk-{}",
                                            cluster.group_key
                                        ))
                                        .ghost()
                                        .xsmall()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .selected(desktop_active)
                                        .tooltip(self.tr(
                                            "点击仅展开浏览器与桌面操控步骤",
                                            "Expand only GUI automation steps in place",
                                        ))
                                        .child(
                                            div()
                                                .text_size(self.ui_text(11.))
                                                .text_color(rgb(c.link))
                                                .child(txt),
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_tool_expansion(&bkey);
                                                this.notify_transcript(cx);
                                            }),
                                        ),
                                    )
                                }),
                        )
                    }),
            )
            .when_some(stage_trail, |card, trail| {
                card.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .text_size(self.ui_text(11.5))
                        .text_color(subtle)
                        .child(trail),
                )
            })
            .when(details_open, |card| {
                card.child(
                    div()
                        .w_full()
                        .h(px(3.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgba(c.settings_border))
                        .h_flex()
                        .gap(px(1.))
                        .when(exp_frac > 0.0, |bar| {
                            bar.child(
                                div()
                                    .h_full()
                                    .w(relative(exp_frac))
                                    .bg(rgba(c.foreground_subtle)),
                            )
                        })
                        .when(trm_frac > 0.0, |bar| {
                            bar.child(div().h_full().w(relative(trm_frac)).bg(rgb(
                                if cluster.error_count > 0 {
                                    c.workflow_error
                                } else {
                                    c.workflow_active
                                },
                            )))
                        })
                        .when(chg_frac > 0.0, |bar| {
                            bar.child(div().h_full().w(relative(chg_frac)).bg(rgb(c.accent_green)))
                        })
                        .when(dsk_frac > 0.0, |bar| {
                            bar.child(div().h_full().w(relative(dsk_frac)).bg(rgb(c.link)))
                        }),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compute_work_groups, format_worked_summary_label, WorkGroupMembership, WorkStageTag,
    };

    #[test]
    fn groups_finished_work_cluster_and_formats_bilingual_stage_labels() {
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
        call2.tool_calls = Some(vec![
            cnx_runtime::ToolCall {
                id: "tc-edit".into(),
                name: "edit_file".into(),
                arguments: serde_json::json!({"path": "src/lib.rs"}),
            },
            cnx_runtime::ToolCall {
                id: "tc-2".into(),
                name: "bash".into(),
                arguments: serde_json::json!({"command": "cargo test"}),
            },
        ]);

        let mut res_edit = cnx_runtime::Message::tool_result("tc-edit", "edit_file", "ok", false);
        res_edit.id = "r_edit".into();
        res_edit.timestamp = 9_000;

        let mut res2 = cnx_runtime::Message::tool_result("tc-2", "bash", "test result: ok", false);
        res2.id = "r2".into();
        res2.timestamp = 14_000;

        let mut reply = cnx_runtime::Message::assistant("All tests pass.");
        reply.id = "a1".into();
        reply.timestamp = 15_000;

        let all = vec![&u, &call1, &res1, &call2, &res_edit, &res2, &reply];
        let completed: std::collections::HashSet<String> = [
            "tc-1".to_string(),
            "tc-edit".to_string(),
            "tc-2".to_string(),
        ]
        .into_iter()
        .collect();

        let map = compute_work_groups("sess-1", &all, 0, all.len(), &completed, false);
        assert_eq!(map.len(), 5);
        match map.get(&1) {
            Some(WorkGroupMembership::Head {
                cluster,
                bucket_mask,
                is_error_row,
            }) => {
                assert!(!is_error_row);
                assert_ne!(bucket_mask & super::WorkSubClusterKind::Explore.bit(), 0);
                assert_eq!(cluster.head_window_idx, 1);
                assert_eq!(cluster.end_window_idx, 5);
                assert_eq!(cluster.step_count, 4);
                assert_eq!(cluster.tool_count, 3);
                assert_eq!(cluster.error_count, 0);
                assert_eq!(
                    cluster.stages,
                    vec![
                        WorkStageTag::AnalyzeCode,
                        WorkStageTag::EditChanges,
                        WorkStageTag::VerifyResult
                    ]
                );
                assert_eq!(cluster.first_changed_file.as_deref(), Some("src/lib.rs"));
                assert_eq!(cluster.duration_ms, Some(12_000));
                assert_eq!(
                    format_worked_summary_label(cluster.duration_ms, cluster.step_count, false),
                    "Execution stages · 4 steps (12s)"
                );
                assert_eq!(
                    format_worked_summary_label(cluster.duration_ms, cluster.step_count, true),
                    "执行过程 · 4 个步骤（耗时 12 秒）"
                );
                assert_eq!(
                    super::format_stage_group_summary_label(Some(135_000), 49, true, true),
                    "正在处理任务 · 已执行 49 步 · 用时 2 分 15 秒"
                );
                assert_eq!(
                    super::format_stage_group_summary_label(Some(135_000), 49, true, false),
                    "Working on task · 49 steps · 2m 15s"
                );
            }
            other => panic!("expected Head at index 1, got {other:?}"),
        }
    }

    #[test]
    fn preserves_stage_grouping_on_multi_step_turns_with_errors_and_folds_long_live_streams() {
        let u = cnx_runtime::Message::user("Run multi-step workflow");
        let mut call1 = cnx_runtime::Message::assistant("");
        call1.id = "c1".into();
        call1.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "tc-1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({"path": "a.py"}),
        }]);
        let mut res1 = cnx_runtime::Message::tool_result("tc-1", "read_file", "print(1)", false);
        res1.id = "r1".into();

        let mut call2 = cnx_runtime::Message::assistant("");
        call2.id = "c2".into();
        call2.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "tc-err".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "python3 a.py"}),
        }]);
        let mut res_err =
            cnx_runtime::Message::tool_result("tc-err", "bash", "AttributeError", true);
        res_err.id = "r_err".into();

        let mut call3 = cnx_runtime::Message::assistant("");
        call3.id = "c3".into();
        call3.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "tc-fix".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "pytest"}),
        }]);
        let mut res_fix = cnx_runtime::Message::tool_result("tc-fix", "bash", "1 passed", false);
        res_fix.id = "r_fix".into();
        let reply = cnx_runtime::Message::assistant("Fixed and verified.");

        let completed: std::collections::HashSet<String> = [
            "tc-1".to_string(),
            "tc-err".to_string(),
            "tc-fix".to_string(),
        ]
        .into_iter()
        .collect();

        let multi_with_err = vec![
            &u, &call1, &res1, &call2, &res_err, &call3, &res_fix, &reply,
        ];
        let grouped = compute_work_groups(
            "s",
            &multi_with_err,
            0,
            multi_with_err.len(),
            &completed,
            false,
        );
        assert_eq!(grouped.len(), 6);
        match grouped.get(&1) {
            Some(WorkGroupMembership::Head { cluster, .. }) => {
                assert_eq!(cluster.error_count, 1);
                assert_eq!(cluster.first_error_message_id.as_deref(), Some("r_err"));
            }
            other => panic!("expected Head, got {other:?}"),
        }
        assert!(matches!(
            grouped.get(&4),
            Some(WorkGroupMembership::Member {
                is_error_row: true,
                ..
            })
        ));

        // Completed 1-step error before formal reply folds into a collapsed work group (#490),
        // while short 2-item streaming tail stays ungrouped.
        let single_err = vec![&u, &call2, &res_err, &reply];
        let single_grouped =
            compute_work_groups("s", &single_err, 0, single_err.len(), &completed, false);
        assert_eq!(single_grouped.len(), 2);
        let short_stream = vec![&u, &call1, &res1];
        assert!(
            compute_work_groups("s", &short_stream, 0, short_stream.len(), &completed, true)
                .is_empty()
        );

        // Long streaming work stream (>= 5 work messages) folds completed prefix steps.
        let long_stream = vec![&u, &call1, &res1, &call2, &res_err, &call3, &res_fix];
        let live_grouped =
            compute_work_groups("s", &long_stream, 0, long_stream.len(), &completed, true);
        assert_eq!(live_grouped.len(), 4);
        assert!(live_grouped.contains_key(&1));
        assert!(!live_grouped.contains_key(&5));
        assert!(!live_grouped.contains_key(&6));
    }
}
