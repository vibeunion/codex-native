//! Pure transcript UX normalizers and Pure-GPUI cards for:
//! - Internal protocol tag stripping (`[Steer]:`) and localized System Guard notices
//! - Bilingual collapsed reasoning digests and unified duration formatting
//! - Workspace-relative / privacy-redacted file path display with middle ellipsis
//! - Structured tool failure diagnosis summaries, stdout/stderr separation, and raw output folding

use super::*;
use std::path::Path;

// ============================================================================
// 1. `[Steer]:` User Prefix & System Guard Notice Parsing (#439)
// ============================================================================

/// Strips the internal `[Steer]:` wire prefix from user messages so the UI can
/// render a localized badge instead of leaking protocol tokens into user prose.
pub(crate) fn split_steer_user_prefix(text: &str) -> (bool, &str) {
    let trimmed = text.trim_start();
    for prefix in ["[Steer]:", "[steer]:", "[STEER]:", "[Steer]", "[steer]"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return (true, rest.trim_start());
        }
    }
    (false, text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SystemGuardNotice {
    pub header: String,
    pub badge: String,
    pub body: String,
    pub is_warning: bool,
}

pub(crate) fn is_system_guard_message(content: &str) -> bool {
    let t = content.trim_start();
    [
        "[Zero-Progress Guard]",
        "[Doom-Loop Guard]",
        "[Doom-Loop 熔断]",
        "[Budget Cap Reached]",
        "[会话预算上限]",
        "[Persistent Goal Mode]",
    ]
    .iter()
    .any(|p| t.starts_with(p))
}

fn extract_backticked_token(text: &str) -> Option<&str> {
    let start = text.find('`')?;
    let rest = &text[start + 1..];
    let end = rest.find('`')?;
    let tok = rest[..end].trim();
    (!tok.is_empty()).then_some(tok)
}

fn extract_first_integer(text: &str) -> Option<usize> {
    text.split(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty())
        .and_then(|s| s.parse::<usize>().ok())
}

pub(crate) fn parse_system_guard_message(content: &str, is_zh: bool) -> Option<SystemGuardNotice> {
    let trimmed = content.trim();
    if let Some(rest) = trimmed.strip_prefix("[Zero-Progress Guard]") {
        let rest = rest.trim();
        let body = if is_zh {
            let tool = extract_backticked_token(rest).unwrap_or("tool");
            let count = extract_first_integer(rest).unwrap_or(3);
            if rest.contains("ping-pong edit loop") || rest.contains("oscillated back") {
                format!(
                    "通过 `{tool}` 修改文件时连续 {count} 次在相同内容状态间往复切换（乒乓编辑循环）。系统已暂停重复试探，并提示助手先核实根因再修改。"
                )
            } else if rest.contains("read-only output") {
                format!(
                    "工具 `{tool}` 连续 {count} 次返回完全相同的只读结果且未推进任务。系统已提示助手汇总已有结论或执行下一步具体操作。"
                )
            } else {
                format!("检测到无进展重复调用：{rest}")
            }
        } else {
            rest.to_string()
        };
        return Some(SystemGuardNotice {
            header: if is_zh {
                "系统守卫提示".into()
            } else {
                "System Guard Notice".into()
            },
            badge: if is_zh {
                "零进展守卫".into()
            } else {
                "Zero-Progress Guard".into()
            },
            body,
            is_warning: true,
        });
    }

    if let Some(rest) = trimmed
        .strip_prefix("[Doom-Loop Guard]")
        .or_else(|| trimmed.strip_prefix("[Doom-Loop 熔断]"))
    {
        let rest = rest.trim();
        let body = if is_zh {
            let tool = extract_backticked_token(rest).unwrap_or("tool");
            let count = extract_first_integer(rest).unwrap_or(3);
            if rest.contains("identical arguments and error") {
                format!(
                    "工具 `{tool}` 使用相同参数连续失败 {count} 次。系统已提示助手切换处理方式或说明阻塞原因，避免死循环重试。"
                )
            } else if let Some((_, summary)) = rest.split_once("and paused:") {
                format!(
                    "工具 `{tool}` 连续失败 {count} 次，系统已自动暂停本轮执行：{}",
                    summary.trim()
                )
            } else {
                rest.to_string()
            }
        } else {
            rest.to_string()
        };
        return Some(SystemGuardNotice {
            header: if is_zh {
                "系统守卫提示".into()
            } else {
                "System Guard Notice".into()
            },
            badge: if is_zh {
                "循环熔断守卫".into()
            } else {
                "Loop Guard".into()
            },
            body,
            is_warning: true,
        });
    }

    if let Some(rest) = trimmed
        .strip_prefix("[Budget Cap Reached]")
        .or_else(|| trimmed.strip_prefix("[会话预算上限]"))
    {
        let rest = rest.trim();
        let body = if is_zh && rest.starts_with("Estimated turn cost ") {
            format!("本轮预估消耗已达到会话预算上限，系统已自动暂停（可在「设置」中提高或清空预算上限后继续）：{rest}")
        } else {
            rest.to_string()
        };
        return Some(SystemGuardNotice {
            header: if is_zh {
                "系统守卫提示".into()
            } else {
                "System Guard Notice".into()
            },
            badge: if is_zh {
                "预算上限守卫".into()
            } else {
                "Budget Guard".into()
            },
            body,
            is_warning: true,
        });
    }

    if let Some(rest) = trimmed.strip_prefix("[Persistent Goal Mode]") {
        let rest = rest.trim();
        let first_line = rest.lines().next().unwrap_or(rest).trim();
        let objective = first_line
            .strip_prefix("Active objective:")
            .map(str::trim)
            .unwrap_or(first_line);
        let body = if is_zh {
            format!("当前持续目标：{objective}（系统自动触发阶段完成度复核与下一步推进）")
        } else {
            format!("Active objective: {objective} (automated milestone verification)")
        };
        return Some(SystemGuardNotice {
            header: if is_zh {
                "系统调度提示".into()
            } else {
                "System Automation Notice".into()
            },
            badge: if is_zh {
                "持续目标推进".into()
            } else {
                "Persistent Goal".into()
            },
            body,
            is_warning: false,
        });
    }

    None
}

pub(crate) fn is_compaction_summary_message(message: &Message) -> bool {
    matches!(
        message.effective_semantic_kind(),
        cnx_runtime::MessageSemanticKind::CompactionSummary
    )
}

pub(crate) fn resolve_system_guard_for_message(
    message: &Message,
    is_zh: bool,
) -> Option<SystemGuardNotice> {
    if let Some(parsed) = parse_system_guard_message(&message.content, is_zh) {
        return Some(parsed);
    }
    let cnx_runtime::MessageSemanticKind::SystemGuard(kind) = message.effective_semantic_kind()
    else {
        return None;
    };
    let clean_body = message.content.trim().to_string();
    Some(match kind {
        cnx_runtime::SystemGuardKind::ZeroProgress => SystemGuardNotice {
            header: if is_zh {
                "系统守卫提示".into()
            } else {
                "System Guard Notice".into()
            },
            badge: if is_zh {
                "无进展循环拦截".into()
            } else {
                "Zero-Progress Guard".into()
            },
            body: clean_body,
            is_warning: true,
        },
        cnx_runtime::SystemGuardKind::DoomLoop => SystemGuardNotice {
            header: if is_zh {
                "系统守卫提示".into()
            } else {
                "System Guard Notice".into()
            },
            badge: if is_zh {
                "连续失败熔断".into()
            } else {
                "Failure Circuit Breaker".into()
            },
            body: clean_body,
            is_warning: true,
        },
        cnx_runtime::SystemGuardKind::BudgetCap => SystemGuardNotice {
            header: if is_zh {
                "系统守卫提示".into()
            } else {
                "System Guard Notice".into()
            },
            badge: if is_zh {
                "会话预算上限".into()
            } else {
                "Session Budget Cap".into()
            },
            body: clean_body,
            is_warning: true,
        },
        cnx_runtime::SystemGuardKind::PersistentGoal => SystemGuardNotice {
            header: if is_zh {
                "系统调度提示".into()
            } else {
                "System Automation Notice".into()
            },
            badge: if is_zh {
                "持续目标推进".into()
            } else {
                "Persistent Goal".into()
            },
            body: clean_body,
            is_warning: false,
        },
    })
}

// ============================================================================
// 2. Unified Reasoning Duration & Localized Collapsed Reasoning Digest (#440, #441)
// ============================================================================

/// Formats a known positive duration using consistent integer-second granularity:
/// `<1s`, `1s`..`59s`, `1m 15s` (never emitting vague "lasted a few seconds" placeholder text).
pub(crate) fn format_reasoning_duration_clean(ms: u64, chinese: bool) -> String {
    if ms < 1_000 {
        return if chinese {
            "<1 秒".to_string()
        } else {
            "<1s".to_string()
        };
    }
    let total_secs = ((ms + 500) / 1_000).max(1);
    if total_secs < 60 {
        return if chinese {
            format!("{total_secs} 秒")
        } else {
            format!("{total_secs}s")
        };
    }
    let mins = total_secs / 60;
    let rem_secs = total_secs % 60;
    if rem_secs == 0 {
        if chinese {
            format!("{mins} 分")
        } else {
            format!("{mins}m")
        }
    } else if chinese {
        format!("{mins} 分 {rem_secs} 秒")
    } else {
        format!("{mins}m {rem_secs}s")
    }
}

pub(crate) fn format_optional_reasoning_duration(ms: Option<u64>, chinese: bool) -> Option<String> {
    ms.filter(|&d| d > 0)
        .map(|d| format_reasoning_duration_clean(d, chinese))
}

pub(super) fn localize_tool_summary_detail(
    kind: &ToolKindLabel,
    detail: &str,
    is_zh: bool,
) -> String {
    let trimmed = detail.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if matches!(kind, ToolKindLabel::Localized("任务清单", "Task Plan")) {
        if let Some(num_str) = trimmed
            .strip_suffix(" steps")
            .or_else(|| trimmed.strip_suffix(" step"))
        {
            if let Ok(n) = num_str.trim().parse::<usize>() {
                return if is_zh {
                    format!("{n} 个步骤")
                } else if n == 1 {
                    "1 step".to_string()
                } else {
                    format!("{n} steps")
                };
            }
        }
        if is_zh {
            match trimmed.to_ascii_lowercase().as_str() {
                "write" | "update" => return "更新清单".into(),
                "read" | "list" => return "查看清单".into(),
                "clear" => return "清空清单".into(),
                _ => {}
            }
        }
    }
    trimmed.to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollapsedReasoningDigest {
    pub summary: String,
    pub is_english_source: bool,
    pub raw_excerpt: String,
}

fn count_cjk_and_ascii_alpha(text: &str) -> (usize, usize) {
    let mut cjk = 0usize;
    let mut alpha = 0usize;
    for ch in text.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            cjk += 1;
        } else if ch.is_ascii_alphabetic() {
            alpha += 1;
        }
    }
    (cjk, alpha)
}

fn strip_english_monologue_lead(line: &str) -> &str {
    let mut s = line.trim();
    for lead in [
        "Wait — ",
        "Wait - ",
        "Wait: ",
        "Wait, ",
        "Hmm — ",
        "Hmm, ",
        "OK — ",
        "OK, ",
        "Okay, ",
        "Actually, ",
        "Now, ",
        "Let's ",
    ] {
        if let Some(rest) = s.strip_prefix(lead) {
            s = rest.trim_start();
            break;
        }
    }
    s
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        let head: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

fn extract_first_cjk_phrase(text: &str) -> Option<String> {
    let mut cur = String::new();
    for ch in text.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&ch)
            || (!cur.is_empty() && (ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')))
        {
            cur.push(ch);
        } else if cur
            .chars()
            .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
            .count()
            >= 2
        {
            break;
        } else {
            cur.clear();
        }
    }
    let cjk_n = cur
        .chars()
        .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
        .count();
    (cjk_n >= 2).then(|| truncate_chars(cur.trim(), 18))
}

fn synthesize_chinese_reasoning_digest(
    raw_reasoning: &str,
    raw_digest: &str,
    tool_calls: Option<&[cnx_runtime::ToolCall]>,
    workspace_dir: &Path,
) -> String {
    let lower = format!(
        "{}\n{}",
        raw_digest.to_ascii_lowercase(),
        raw_reasoning
            .chars()
            .take(360)
            .collect::<String>()
            .to_ascii_lowercase()
    );

    if lower.contains("user confirmed")
        || lower.contains("site assumed")
        || lower.contains("non-blocking, default")
    {
        if let Some(cjk_topic) = extract_first_cjk_phrase(raw_digest) {
            return format!("确认环境与前置选项（{cjk_topic}），规划后续执行步骤");
        }
        return "确认用户选项与环境约束，规划后续执行步骤".into();
    }
    if lower.contains("clone ok") || lower.contains("git clone") {
        return "已完成仓库克隆并核对当前提交版本".into();
    }
    if lower.contains("returned 200")
        || lower.contains("verify get")
        || lower.contains("both puts")
        || lower.contains("status 200")
        || lower.contains("http 200")
        || lower.contains("http 201")
    {
        return "核验接口响应状态与回读校验结果".into();
    }
    if (lower.contains("\"open\" shows")
        || lower.contains("open issues")
        || lower.contains("new issues"))
        && lower.contains("issue")
    {
        return "核查现有工单状态与编号范围，确认查重结果".into();
    }
    if lower.contains("file was written")
        || raw_digest.contains("成功写入")
        || lower.contains("successfully wrote")
    {
        return "核对文件写入字符数与内容完整性".into();
    }
    if lower.contains("traceback")
        || lower.contains("attributeerror")
        || lower.contains("timed out")
        || lower.contains("escapes the workspace")
    {
        return "分析上一步工具报错原因并调整执行方案".into();
    }
    if lower.contains("255") && (lower.contains("title") || lower.contains("byte")) {
        return "预检标题字节长度与外发字段格式约束".into();
    }

    if let Some(first_call) = tool_calls.and_then(|calls| calls.first()) {
        match first_call.name.as_str() {
            "read_file" | "read" => {
                if let Some(p) = first_call.arguments.get("path").and_then(|v| v.as_str()) {
                    let fp = format_tool_path_for_display(p, workspace_dir);
                    let (leaf, _) = crate::brand_icons::split_display_path(&fp.inline_display);
                    return format!("分析上下文并读取文件 {leaf}");
                }
                return "分析上下文并读取目标文件".into();
            }
            "write_file" | "write" | "edit_file" | "edit" | "apply_patch" => {
                if let Some(p) = first_call.arguments.get("path").and_then(|v| v.as_str()) {
                    let fp = format_tool_path_for_display(p, workspace_dir);
                    let (leaf, _) = crate::brand_icons::split_display_path(&fp.inline_display);
                    return format!("整理修改方案并更新文件 {leaf}");
                }
                return "整理修改方案并应用代码变更".into();
            }
            "grep" | "find" | "search" | "find_files" | "kb_search" => {
                return "梳理线索并检索相关代码与文档".into();
            }
            "todo" => {
                return "梳理当前进展并更新任务步骤清单".into();
            }
            "ask_user_question" | "ask_question" => {
                return "整理待确认选项并向用户发起澄清".into();
            }
            "browser" | "desktop" => {
                return "分析界面状态并准备执行自动化操作".into();
            }
            "bash" | "exec_command" | "execute" | "shell" => {
                let cmd = first_call
                    .arguments
                    .get("command")
                    .or_else(|| first_call.arguments.get("program"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if cmd.contains("git clone") {
                    return "准备克隆代码仓库并初始化工作目录".into();
                }
                if cmd.contains("git ") {
                    return "核对仓库版本状态并执行 Git 操作".into();
                }
                if cmd.contains("cargo ") || cmd.contains("pytest") || cmd.contains("npm test") {
                    return "运行构建或测试命令验证当前修改".into();
                }
                if cmd.contains("curl ") {
                    return "准备调用远端接口并校验返回数据".into();
                }
                if cmd.contains("python") {
                    return "运行辅助脚本处理数据并校验结果".into();
                }
                return "分析执行路径并准备运行终端命令".into();
            }
            _ => {}
        }
    }

    "梳理当前上下文并规划下一步执行动作".into()
}

pub(crate) fn present_collapsed_reasoning_digest(
    reasoning: &str,
    tool_calls: Option<&[cnx_runtime::ToolCall]>,
    workspace_dir: &Path,
    is_zh: bool,
    max_chars: usize,
) -> Option<CollapsedReasoningDigest> {
    let raw_digest = extract_reasoning_digest(reasoning, max_chars)?;
    if !is_zh {
        return Some(CollapsedReasoningDigest {
            summary: raw_digest.clone(),
            is_english_source: false,
            raw_excerpt: raw_digest,
        });
    }

    // Check whether any heading or meaningful line is already clean Chinese prose.
    let mut best_chinese_line: Option<String> = None;
    for raw_line in reasoning.lines() {
        let cleaned = clean_reasoning_line(raw_line);
        let stripped = strip_english_monologue_lead(&cleaned);
        if stripped.is_empty() {
            continue;
        }
        let (cjk, alpha) = count_cjk_and_ascii_alpha(stripped);
        if cjk >= 4 && cjk * 2 >= alpha {
            best_chinese_line = Some(truncate_chars(stripped, max_chars));
            if raw_line.trim_start().starts_with('#') || raw_line.trim_start().starts_with("**") {
                break;
            }
        }
    }

    if let Some(zh_line) = best_chinese_line {
        let (raw_cjk, raw_alpha) = count_cjk_and_ascii_alpha(&raw_digest);
        let had_english_wrapper = raw_alpha > raw_cjk * 2;
        return Some(CollapsedReasoningDigest {
            summary: zh_line,
            is_english_source: had_english_wrapper,
            raw_excerpt: raw_digest,
        });
    }

    let (cjk, alpha) = count_cjk_and_ascii_alpha(&raw_digest);
    if cjk >= 4 && cjk * 2 >= alpha {
        return Some(CollapsedReasoningDigest {
            summary: raw_digest.clone(),
            is_english_source: false,
            raw_excerpt: raw_digest,
        });
    }

    let localized = truncate_chars(
        &synthesize_chinese_reasoning_digest(reasoning, &raw_digest, tool_calls, workspace_dir),
        max_chars,
    );
    Some(CollapsedReasoningDigest {
        summary: localized,
        is_english_source: alpha > 0,
        raw_excerpt: raw_digest,
    })
}

// ============================================================================
// 3. Workspace-Relative & Privacy-Redacted File Path Display (#444)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FormattedToolPath {
    pub inline_display: String,
    pub readable_full_path: String,
    pub copy_path: String,
    pub was_compacted: bool,
}

fn strip_win_verbatim(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    }
}

fn normalize_slashes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_slash = false;
    for ch in raw.chars() {
        if ch == '\\' || ch == '/' {
            if !prev_slash || out.is_empty() {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

fn strip_prefix_path_insensitive<'a>(full_norm: &'a str, base_norm: &str) -> Option<&'a str> {
    if base_norm.is_empty() || base_norm == "/" {
        return None;
    }
    let is_win_drive =
        full_norm.as_bytes().get(1) == Some(&b':') || base_norm.as_bytes().get(1) == Some(&b':');
    if is_win_drive {
        if full_norm.len() > base_norm.len()
            && full_norm.as_bytes().get(base_norm.len()) == Some(&b'/')
            && full_norm
                .get(..base_norm.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(base_norm))
        {
            return full_norm.get(base_norm.len() + 1..);
        }
        return None;
    }
    full_norm
        .strip_prefix(base_norm)
        .and_then(|rest| rest.strip_prefix('/'))
}

fn redact_machine_temp_or_home_prefix(norm_path: &str) -> (String, bool) {
    let lower = norm_path.to_ascii_lowercase();

    // Windows: C:/Users/<user>/AppData/Local/Temp/<rest>
    if lower.as_bytes().get(1) == Some(&b':')
        && lower
            .get(2..)
            .is_some_and(|tail| tail.starts_with("/users/"))
    {
        if let Some(after_users) = norm_path.get(9..) {
            if let Some(slash_idx) = after_users.find('/') {
                let user_rel = after_users.get(slash_idx + 1..).unwrap_or("");
                let user_rel_lower = user_rel.to_ascii_lowercase();
                for temp_marker in ["appdata/local/temp/", "appdata/local/tmp/"] {
                    if user_rel_lower.starts_with(temp_marker) {
                        let rest = user_rel.get(temp_marker.len()..).unwrap_or("");
                        if !rest.is_empty() {
                            return (rest.to_string(), true);
                        }
                    }
                }
                if !user_rel.is_empty() {
                    return (format!("~/{user_rel}"), true);
                }
            }
        }
    }

    // Windows system temp: C:/Windows/Temp/<rest> or C:/Temp/<rest>
    if lower.as_bytes().get(1) == Some(&b':') {
        for sys_temp in ["/windows/temp/", "/temp/", "/tmp/"] {
            if lower
                .get(2..)
                .is_some_and(|tail| tail.starts_with(sys_temp))
            {
                let rest = norm_path.get(2 + sys_temp.len()..).unwrap_or("");
                if !rest.is_empty() {
                    return (rest.to_string(), true);
                }
            }
        }
    }

    // macOS /private/var/folders/<a>/<b>/T/<rest> or /var/folders/<a>/<b>/T/<rest>
    for vf_prefix in ["/private/var/folders/", "/var/folders/"] {
        if let Some(after_vf) = norm_path.strip_prefix(vf_prefix) {
            let parts: Vec<&str> = after_vf.splitn(4, '/').collect();
            if parts.len() == 4 && parts[2] == "T" && !parts[3].is_empty() {
                return (parts[3].to_string(), true);
            }
        }
    }

    // Unix /private/tmp/<repo>/<rest> or /tmp/<repo>/<rest>
    for tmp_prefix in ["/private/tmp/", "/tmp/"] {
        if let Some(rest) = norm_path.strip_prefix(tmp_prefix) {
            if rest.contains('/') {
                return (rest.to_string(), true);
            }
        }
    }

    // Unix home: /Users/<user>/<rest> or /home/<user>/<rest>
    for home_root in ["/Users/", "/home/"] {
        if let Some(after_root) = norm_path.strip_prefix(home_root) {
            if let Some(slash_idx) = after_root.find('/') {
                let rest = &after_root[slash_idx + 1..];
                if !rest.is_empty() {
                    return (format!("~/{rest}"), true);
                }
            }
        }
    }

    (norm_path.to_string(), false)
}

fn compact_middle_preserving_top_and_leaf(path: &str, max_parent_chars: usize) -> (String, bool) {
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() <= 3 {
        return (path.to_string(), false);
    }
    let leaf = segs[segs.len() - 1];
    let parent_segs = &segs[..segs.len() - 1];
    let parent_joined = parent_segs.join("/");
    if parent_segs.len() <= 3 && parent_joined.chars().count() <= max_parent_chars {
        return (path.to_string(), false);
    }
    let top = parent_segs[0];
    let immediate_parent = parent_segs[parent_segs.len() - 1];
    let leading_slash = if path.starts_with('/') { "/" } else { "" };
    if top == "~" && parent_segs.len() >= 3 {
        let second = parent_segs[1];
        let candidate_parent = format!("~/{second}/…/{immediate_parent}");
        if candidate_parent.chars().count() <= max_parent_chars + 6 {
            return (format!("{candidate_parent}/{leaf}"), true);
        }
    }
    (
        format!("{leading_slash}{top}/…/{immediate_parent}/{leaf}"),
        true,
    )
}

pub(crate) fn format_tool_path_for_display(
    raw_path: &str,
    workspace_dir: &Path,
) -> FormattedToolPath {
    let clean_raw = strip_win_verbatim(raw_path.trim());
    let norm_full = normalize_slashes(&clean_raw);
    let ws_clean = strip_win_verbatim(&workspace_dir.to_string_lossy());
    let norm_ws = normalize_slashes(&ws_clean);

    if let Some(rel) = strip_prefix_path_insensitive(&norm_full, &norm_ws) {
        let (inline_display, mid_compacted) = compact_middle_preserving_top_and_leaf(rel, 42);
        return FormattedToolPath {
            inline_display,
            readable_full_path: rel.to_string(),
            copy_path: rel.to_string(),
            was_compacted: mid_compacted || norm_full != rel,
        };
    }

    let (redacted, was_redacted) = redact_machine_temp_or_home_prefix(&norm_full);
    let (inline_display, mid_compacted) = compact_middle_preserving_top_and_leaf(&redacted, 42);
    FormattedToolPath {
        inline_display,
        readable_full_path: redacted,
        copy_path: norm_full,
        was_compacted: was_redacted || mid_compacted,
    }
}

// ============================================================================
// 4. Structured Tool Error Diagnosis, Stdout/Stderr Split & Hint Extraction (#443, #439, #444)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedToolErrorOutput {
    pub headline: String,
    pub impact_note: String,
    pub key_error_line: Option<String>,
    pub referenced_path: Option<FormattedToolPath>,
    pub app_hints: Vec<String>,
    pub stdout_text: String,
    pub stderr_text: String,
    pub exit_code: Option<i32>,
    pub raw_line_count: usize,
}

fn localize_application_hint(raw_hint: &str, is_zh: bool) -> String {
    let trimmed = raw_hint.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains(cnx_protocol::git_env::HOST_GIT_NOT_INSTALLED_HINT) {
        return if is_zh {
            cnx_protocol::git_env::git_remediation_zh()
        } else {
            cnx_protocol::git_env::git_remediation_en()
        };
    }
    if !is_zh {
        return trimmed.to_string();
    }
    if lower.contains("do not retry the identical broad scan")
        || lower.contains("narrow the target path/filter")
    {
        return "缩小目标路径或过滤条件，或将耗时大脚本拆分为更小的步骤执行，避免原样重试全量扫描。"
            .into();
    }
    if lower.contains("sandboxmode::readonly") || lower.contains("read-only sandbox policy") {
        return "当前命令运行在只读沙箱策略（ReadOnly）下，文件系统写入已被安全拦截；如需写入请切换工作区读写权限。"
            .into();
    }
    if lower.contains("low integrity") || lower.contains("s-1-16-4096") {
        return "当前宿主进程运行在 Windows 低完整性级别（Low IL），需在管理员终端修复应用安装目录完整性标签 (OI)(CI)M。"
            .into();
    }
    trimmed.to_string()
}

fn parse_timeout_seconds(text: &str) -> Option<u64> {
    let marker = "Command timed out after ";
    let pos = text.find(marker)?;
    let rest = &text[pos + marker.len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok()
}

fn extract_python_exception_line(stderr: &str) -> Option<String> {
    const PY_EXCEPTIONS: &[&str] = &[
        "AttributeError:",
        "ModuleNotFoundError:",
        "ImportError:",
        "SyntaxError:",
        "IndentationError:",
        "TypeError:",
        "ValueError:",
        "KeyError:",
        "IndexError:",
        "FileNotFoundError:",
        "PermissionError:",
        "NameError:",
        "ZeroDivisionError:",
        "RuntimeError:",
        "AssertionError:",
        "JSONDecodeError:",
        "json.decoder.JSONDecodeError:",
        "UnicodeDecodeError:",
        "UnicodeEncodeError:",
        "subprocess.CalledProcessError:",
        "urllib.error.HTTPError:",
        "urllib.error.URLError:",
    ];
    for line in stderr.lines().rev() {
        let trimmed = line.trim();
        if PY_EXCEPTIONS
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
        {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn extract_path_error_target(raw: &str) -> Option<(&'static str, String)> {
    for (prefix, kind) in [
        ("Path escapes the workspace:", "escape"),
        ("Path is unavailable:", "unavailable"),
        ("Path contains a symlink:", "symlink"),
        ("No such file or directory:", "missing"),
    ] {
        if let Some(pos) = raw.find(prefix) {
            let after = raw[pos + prefix.len()..]
                .lines()
                .next()
                .unwrap_or("")
                .trim();
            if !after.is_empty() {
                return Some((kind, after.to_string()));
            }
        }
    }
    None
}

pub(crate) fn looks_like_unflagged_tool_error(raw_output: &str) -> bool {
    let trimmed = raw_output.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("Error: ")
        || trimmed.starts_with("Command failed")
        || trimmed.contains("Traceback (most recent call last):")
    {
        return true;
    }
    for marker in ["[process exited with code ", "[exit code "] {
        if let Some(idx) = trimmed.rfind(marker) {
            let after = &trimmed[idx + marker.len()..];
            let code_str: String = after
                .chars()
                .take_while(|c| *c == '-' || c.is_ascii_digit())
                .collect();
            if !code_str.is_empty() && code_str != "0" {
                return true;
            }
        }
    }
    false
}

pub(crate) fn parse_structured_tool_error(
    tool_name: &str,
    raw_output: &str,
    workspace_dir: &Path,
    is_zh: bool,
) -> ParsedToolErrorOutput {
    let mut cleaned = raw_output.trim();
    if let Some(rest) = cleaned.strip_prefix("Error: ") {
        cleaned = rest.trim();
    }

    let mut exit_code: Option<i32> = None;
    let mut app_hints: Vec<String> = Vec::new();
    let mut kept_lines: Vec<String> = Vec::new();
    let mut has_missing_git_hint = false;

    for line in cleaned.lines() {
        let t = line.trim();
        if let Some(inner) = t.strip_prefix("[hint:").and_then(|s| s.strip_suffix(']')) {
            if inner
                .to_ascii_lowercase()
                .contains(cnx_protocol::git_env::HOST_GIT_NOT_INSTALLED_HINT)
            {
                has_missing_git_hint = true;
            }
            let hint = localize_application_hint(inner, is_zh);
            if !hint.is_empty() && !app_hints.contains(&hint) {
                app_hints.push(hint);
            }
            continue;
        }
        if let Some(code_str) = t
            .strip_prefix("[process exited with code ")
            .and_then(|s| s.strip_suffix(']'))
        {
            exit_code = code_str.trim().parse::<i32>().ok();
            continue;
        }
        // Handle legacy inline timeout parenthetical advice from saved sessions.
        if t.starts_with("Command timed out after ") {
            if let Some(paren_pos) = t.find(" (do not retry ") {
                let base_err = t[..paren_pos].trim().to_string();
                let advice = t[paren_pos + 2..].trim_end_matches(')').trim();
                let hint = localize_application_hint(advice, is_zh);
                if !hint.is_empty() && !app_hints.contains(&hint) {
                    app_hints.push(hint);
                }
                kept_lines.push(base_err);
                continue;
            }
        }
        kept_lines.push(line.to_string());
    }

    let joined_body = kept_lines.join("\n");
    let raw_line_count = joined_body
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count()
        .max(1);

    let (stdout_text, stderr_text) = if let Some(pos) = joined_body.find("[stderr]: ") {
        let out_part = joined_body[..pos].trim().to_string();
        let err_part = joined_body[pos + "[stderr]: ".len()..].trim().to_string();
        (out_part, err_part)
    } else if let Some(rest) = joined_body.trim_start().strip_prefix("[stderr]:") {
        (String::new(), rest.trim().to_string())
    } else {
        (String::new(), joined_body.trim().to_string())
    };

    let diag_source = if !stderr_text.is_empty() {
        stderr_text.as_str()
    } else {
        stdout_text.as_str()
    };

    let referenced_path = extract_path_error_target(diag_source)
        .map(|(_, p)| format_tool_path_for_display(&p, workspace_dir));

    let py_exc = extract_python_exception_line(diag_source);
    let timeout_secs = parse_timeout_seconds(diag_source);
    let lower_diag = diag_source.to_ascii_lowercase();

    let (headline, impact_note, key_error_line) = if let Some(secs) = timeout_secs {
        if is_zh {
            (
                format!("命令执行超时（已超过 {secs} 秒限制）"),
                "当前耗时命令已被安全终止；助手通常会缩小路径范围或拆分为小步骤继续，无需人工干预。"
                    .into(),
                None,
            )
        } else {
            (
                format!("Command timed out after {secs} seconds"),
                "The long-running process was terminated; the agent will narrow its scope or split the step."
                    .into(),
                None,
            )
        }
    } else if let Some((path_kind, _)) = extract_path_error_target(diag_source) {
        match (path_kind, is_zh) {
            ("escape", true) => (
                "文件路径超出当前工作区范围（已安全拦截）".into(),
                "目标文件位于当前打开的工作区目录之外；请切换到对应项目后继续操作，助手不会重复尝试读取或绕过安全限制。"
                    .into(),
                None,
            ),
            ("escape", false) => (
                "File path is outside the active workspace root".into(),
                "The target file belongs to another project. Switch to that project to continue; the agent will stop retrying the blocked path."
                    .into(),
                None,
            ),
            (_, true) => (
                "目标文件或目录不可用".into(),
                "指定路径不存在或无法访问；助手将重新检索并修正文件路径。".into(),
                None,
            ),
            (_, false) => (
                "Target file or directory is unavailable".into(),
                "The requested path could not be found; the agent will locate the valid path."
                    .into(),
                None,
            ),
        }
    } else if has_missing_git_hint
        || ((lower_diag.contains("git") || lower_diag.contains("fetch_head"))
            && cnx_protocol::git_env::looks_like_missing_git_failure("", None, diag_source, false))
    {
        let fallback_hint = if is_zh {
            cnx_protocol::git_env::git_remediation_zh()
        } else {
            cnx_protocol::git_env::git_remediation_en()
        };
        if !app_hints.contains(&fallback_hint) {
            app_hints.push(fallback_hint);
        }
        let key_line = py_exc.or_else(|| {
            diag_source
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .map(|l| truncate_chars(l.trim(), 120))
        });
        if is_zh {
            (
                "本机未安装 Git（无法执行 git 命令或脚本子进程）".into(),
                format!(
                    "当前系统未检测到 Git 可执行程序，依赖 git 的命令或辅助脚本无法运行；请先执行 `{}` 安装 Git，安装后无需重启应用即可自动识别。",
                    cnx_protocol::git_env::git_install_command_for_current_os()
                ),
                key_line,
            )
        } else {
            (
                "Git is not installed on this machine".into(),
                format!(
                    "No Git executable was found on this host, so git commands and scripts spawning git cannot run; install Git via `{}` and retry without restarting.",
                    cnx_protocol::git_env::git_install_command_for_current_os()
                ),
                key_line,
            )
        }
    } else if let Some(exc) = py_exc {
        let exc_type = exc.split(':').next().unwrap_or("Python Error").trim();
        if is_zh {
            (
                format!("脚本执行异常（Python {exc_type}）"),
                "辅助脚本运行出错；助手会自动读取下方异常行并修正脚本后重试，通常无需人工干预。"
                    .into(),
                Some(exc),
            )
        } else {
            (
                format!("Script execution failed (Python {exc_type})"),
                "The helper script raised an exception; the agent will inspect the error line and self-correct."
                    .into(),
                Some(exc),
            )
        }
    } else if lower_diag.contains("permission denied")
        || lower_diag.contains("access is denied")
        || lower_diag.contains("blocked by")
        || lower_diag.contains("read-only sandbox")
        || diag_source.contains("拒绝访问")
    {
        let first = diag_source
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| truncate_chars(l.trim(), 120));
        if is_zh {
            (
                "操作因权限或安全沙箱策略被拦截".into(),
                "当前沙箱或系统权限阻止了该操作；请查看下方策略说明，或按需调整会话权限模式。"
                    .into(),
                first,
            )
        } else {
            (
                "Operation blocked by permissions or sandbox policy".into(),
                "Active sandbox or OS permissions prevented this action; review the policy details below."
                    .into(),
                first,
            )
        }
    } else if lower_diag.contains("command not found")
        || lower_diag.contains("is not recognized as")
        || lower_diag.contains("no such file or directory")
    {
        let first = diag_source
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map(|l| truncate_chars(l.trim(), 120));
        if is_zh {
            (
                "未找到目标命令或文件".into(),
                "当前环境中缺少该命令或路径有误；助手将自动改用内置工具或替代路径。".into(),
                first,
            )
        } else {
            (
                "Command or target file not found".into(),
                "The binary or file path was not found; the agent will fall back to an available tool or path."
                    .into(),
                first,
            )
        }
    } else {
        let code_sfx_zh = exit_code
            .map(|c| format!("（退出码 {c}）"))
            .unwrap_or_default();
        let code_sfx_en = exit_code
            .map(|c| format!(" (exit code {c})"))
            .unwrap_or_default();
        let key_line = diag_source
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map(|l| truncate_chars(l.trim(), 140));
        let tool_lbl_zh = match tool_name {
            "bash" | "exec_command" | "execute" | "shell" => "终端命令",
            "read_file" | "read" => "文件读取",
            "write_file" | "write" => "文件写入",
            "edit_file" | "edit" | "apply_patch" => "文件编辑",
            "browser" => "浏览器操作",
            "desktop" => "桌面控制",
            _ => "工具调用",
        };
        if is_zh {
            (
                format!("{tool_lbl_zh}执行失败{code_sfx_zh}"),
                "步骤返回错误输出；助手将结合报错信息自动修正参数或采用备选方案。".into(),
                key_line,
            )
        } else {
            (
                format!("Tool `{tool_name}` failed{code_sfx_en}"),
                "This step returned an error; the agent will adjust parameters or try an alternative approach."
                    .into(),
                key_line,
            )
        }
    };

    ParsedToolErrorOutput {
        headline,
        impact_note,
        key_error_line,
        referenced_path,
        app_hints,
        stdout_text,
        stderr_text,
        exit_code,
        raw_line_count,
    }
}

// ============================================================================
// 5. Pure-GPUI Renderers on `PiDesktopApp`
// ============================================================================

impl PiDesktopApp {
    pub(super) fn render_system_guard_card(
        &self,
        message_id: &str,
        notice: &SystemGuardNotice,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let accent = if notice.is_warning {
            c.workflow_active
        } else {
            c.link
        };
        let copy_body = notice.body.clone();
        let copy_id = message_id.to_string();

        div()
            .id(SharedString::from(format!("sys-guard-card-{message_id}")))
            .w_full()
            .min_w_0()
            .px(px(12.))
            .py(px(9.))
            .rounded(px(10.))
            .border_1()
            .border_color(if notice.is_warning {
                rgba((c.workflow_active << 8) | 0x55)
            } else {
                rgba(c.settings_border)
            })
            .bg(rgb(c.card_bg))
            .v_flex()
            .gap(px(5.))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(crate::brand_icons::vector_micro_icon(
                                crate::brand_icons::VectorMicroGlyph::Shield,
                                13.5,
                                accent,
                            ))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .font_semibold()
                                    .text_color(rgb(accent))
                                    .child(notice.header.clone()),
                            )
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(rgba(c.card_user_bg))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .text_size(px(10.5))
                                    .font_medium()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(notice.badge.clone()),
                            ),
                    )
                    .child(
                        Button::new(format!("sys-guard-copy-{copy_id}"))
                            .ghost()
                            .xsmall()
                            .child(self.tr("复制", "Copy"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy_body.clone(),
                                ));
                                this.status_message =
                                    this.tr("已复制系统提示", "Copied system notice").into();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(self.ui_text(12.5))
                    .line_height(relative(1.5))
                    .text_color(rgb(c.text_primary))
                    .child(gpui_kit::base::SelectableText::new(
                        format!("sys-guard-body-{message_id}"),
                        notice.body.clone(),
                    )),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_structured_tool_error_card(
        &self,
        message_id: &str,
        tool_call_id: &str,
        tool_name: &str,
        command_text: Option<&str>,
        raw_output: &str,
        content_width: Pixels,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let ws = self.active_workspace_dir();
        let parsed = parse_structured_tool_error(tool_name, raw_output, &ws, is_zh);
        let prefill_draft = self.input_state.read(cx).value().to_string();
        let is_workspace_escape = parsed.headline.contains("超出当前工作区范围")
            || parsed
                .headline
                .to_ascii_lowercase()
                .contains("outside the active workspace");
        let escape_target_root = if is_workspace_escape {
            parsed.referenced_path.as_ref().and_then(|fp| {
                let raw_target = fp.copy_path.trim();
                if raw_target.is_empty() {
                    return None;
                }
                let target = PathBuf::from(raw_target);
                let target_canon = std::fs::canonicalize(&target).ok();
                let ws_canon = std::fs::canonicalize(&ws).ok();
                let roots = self
                    .project_nav
                    .project_menu
                    .read(cx)
                    .delegate()
                    .roots()
                    .to_vec();
                roots
                    .into_iter()
                    .filter(|root| {
                        let root_canon = std::fs::canonicalize(root).ok();
                        root_canon != ws_canon && *root != ws
                    })
                    .find(|root| {
                        let root_canon = std::fs::canonicalize(root).ok();
                        target_canon.as_ref().is_some_and(|target| {
                            root_canon
                                .as_ref()
                                .is_some_and(|root| target.starts_with(root))
                        }) || target.starts_with(root)
                    })
            })
        } else {
            None
        };
        let raw_toggle_key = format!("tool-raw-err:{}:{tool_call_id}", self.session.id);
        let raw_open = self.transcript_ui.expanded_tools.contains(&raw_toggle_key);
        let has_raw_details = !parsed.stdout_text.is_empty() || !parsed.stderr_text.is_empty();

        let toggle_lbl = if raw_open {
            self.tr("收起原始输出", "Hide raw output").to_string()
        } else if is_zh {
            format!("查看原始输出（{} 行）", parsed.raw_line_count)
        } else {
            format!("View raw output ({} lines)", parsed.raw_line_count)
        };
        let copy_raw = raw_output.to_string();

        div()
            .id(SharedString::from(format!(
                "structured-tool-err-{tool_call_id}"
            )))
            .min_w_0()
            .mt(px(5.))
            .mb(px(4.))
            .px(px(11.))
            .py(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.destructive_border))
            .bg(rgb(c.panel_bg))
            .v_flex()
            .gap(px(6.))
            .when_some(command_text, |panel, cmd| {
                panel.child(self.execute_command_block(
                    tool_call_id,
                    cmd,
                    content_width,
                    c,
                    window,
                    cx,
                ))
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Icon::new(Glyph::Info)
                                            .size(px(13.5))
                                            .flex_shrink_0()
                                            .text_color(rgb(c.workflow_error)),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(self.ui_text(12.5))
                                            .font_semibold()
                                            .text_color(rgb(c.text_primary))
                                            .child(parsed.headline.clone()),
                                    )
                                    .when_some(parsed.exit_code, |row, code| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.))
                                                .py(px(0.5))
                                                .rounded(px(4.))
                                                .bg(rgba(c.destructive_surface))
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(10.))
                                                .font_medium()
                                                .text_color(rgb(c.workflow_error))
                                                .child(if is_zh {
                                                    format!("退出码 {code}")
                                                } else {
                                                    format!("exit {code}")
                                                }),
                                        )
                                    }),
                            )
                            .when(has_raw_details, |hdr| {
                                let tkey = raw_toggle_key.clone();
                                hdr.child(
                                    div()
                                        .flex_shrink_0()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!(
                                                "tool-err-raw-toggle-{tool_call_id}"
                                            ))
                                            .ghost()
                                            .xsmall()
                                            .child(toggle_lbl)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_tool_expansion(&tkey);
                                                this.notify_transcript(cx);
                                            })),
                                        )
                                        .child(
                                            Button::new(format!(
                                                "tool-err-raw-copy-{tool_call_id}"
                                            ))
                                            .ghost()
                                            .xsmall()
                                            .tooltip(self.tr(
                                                "复制报错：复制完整命令与原始错误输出到剪贴板，便于排查或分享",
                                                "Copy raw error: copy full command and error output to clipboard",
                                            ))
                                            .child(self.tr("复制报错", "Copy"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(
                                                        copy_raw.clone(),
                                                    ),
                                                );
                                                this.status_message = this
                                                    .tr("已复制原始报错", "Copied raw error")
                                                    .into();
                                                cx.notify();
                                            })),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(self.ui_text(11.5))
                            .line_height(relative(1.42))
                            .text_color(rgba(c.foreground_subtle))
                            .child(parsed.impact_note),
                    ),
            )
            .when_some(parsed.referenced_path, |panel, fp| {
                let path_to_copy = fp.copy_path.clone();
                let display_path = fp.readable_full_path.clone();
                panel.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(8.))
                        .py(px(4.5))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgba(c.card_user_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "err-path-scroll-{tool_call_id}"
                                )))
                                .min_w_0()
                                .flex_1()
                                .overflow_x_scroll()
                                .whitespace_nowrap()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(self.ui_text(11.))
                                .text_color(rgb(c.text_primary))
                                .child(display_path),
                        )
                        .child(
                            Button::new(format!("err-copy-path-{tool_call_id}"))
                                .ghost()
                                .xsmall()
                                .flex_shrink_0()
                                .child(self.tr("复制路径", "Copy path"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        path_to_copy.clone(),
                                    ));
                                    this.status_message =
                                        this.tr("已复制文件路径", "Copied file path").into();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(parsed.key_error_line, |panel, key_line| {
                panel.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(8.))
                        .py(px(4.5))
                        .rounded(px(7.))
                        .border_l_2()
                        .border_color(rgb(c.workflow_error))
                        .bg(rgba(c.destructive_surface))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(self.ui_text(11.))
                        .line_height(relative(1.42))
                        .text_color(rgb(c.text_primary))
                        .child(gpui_kit::base::SelectableText::new(
                            format!("tool-err-keyline-{message_id}"),
                            key_line,
                        )),
                )
            })
            .when(!parsed.app_hints.is_empty(), |panel| {
                panel.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(8.))
                        .py(px(5.5))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(rgba(c.dock_border_active))
                        .bg(rgba(c.card_user_bg))
                        .v_flex()
                        .gap(px(2.5))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_semibold()
                                .text_color(rgb(c.link))
                                .child(self.tr("应用建议", "Suggestion")),
                        )
                        .children(parsed.app_hints.into_iter().map(|hint| {
                            div()
                                .text_size(self.ui_text(11.5))
                                .line_height(relative(1.42))
                                .text_color(rgb(c.text_primary))
                                .child(hint)
                        })),
                )
            })
            .when_some(escape_target_root, |panel, root| {
                let root_name = root
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| root.display().to_string());
                let root_switch = root.clone();
                let root_other = root.clone();
                let draft_switch = prefill_draft.clone();
                let draft_other = prefill_draft.clone();
                panel.child(
                    div()
                        .w_full()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Button::new("tool-err-switch-project")
                                .secondary()
                                .xsmall()
                                .child(if is_zh {
                                    format!("切换至 {root_name}")
                                } else {
                                    format!("Switch to {root_name}")
                                })
                                .on_click(cx.listener(move |_this, _, _, cx| {
                                    cx.emit(projects::ProjectEvent::OpenProjectThread {
                                        root: root_switch.clone(),
                                        session_id: None,
                                        start_new: true,
                                        start_worktree: false,
                                        prefill: (!draft_switch.trim().is_empty())
                                            .then(|| draft_switch.clone()),
                                    });
                                })),
                        )
                        .child(
                            Button::new("tool-err-choose-other-project")
                                .ghost()
                                .xsmall()
                                .child(self.tr("选择其他项目", "Choose another project"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let _ = &root_other;
                                    if !draft_other.trim().is_empty() {
                                        this.prefill_composer_draft(
                                            draft_other.clone(),
                                            window,
                                            cx,
                                        );
                                    }
                                    this.select_project(None, window, cx);
                                })),
                        ),
                )
            })
            .when(raw_open && has_raw_details, |panel| {
                panel.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .v_flex()
                        .gap(px(8.))
                        .when(!parsed.stdout_text.is_empty(), |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .bg(rgba(c.card_user_bg))
                                    .p(px(9.))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .px(px(5.))
                                                    .py(px(0.5))
                                                    .rounded(px(4.))
                                                    .bg(rgb(c.card_bg))
                                                    .font_family(
                                                        cx.theme().mono_font_family.clone(),
                                                    )
                                                    .text_size(px(10.))
                                                    .font_semibold()
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child("STDOUT"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtlest))
                                                    .child(self.tr("标准输出", "Standard output")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "tool-err-stdout-{message_id}"
                                            )))
                                            .max_h(px(140.))
                                            .overflow_y_scroll()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(self.ui_text(11.5))
                                            .line_height(relative(1.45))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(gpui_kit::base::SelectableText::new(
                                                format!("tool-err-stdout-txt-{message_id}"),
                                                parsed.stdout_text.clone(),
                                            )),
                                    ),
                            )
                        })
                        .when(!parsed.stderr_text.is_empty(), |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgba(c.destructive_border))
                                    .bg(rgba(c.destructive_surface))
                                    .p(px(9.))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .px(px(5.))
                                                    .py(px(0.5))
                                                    .rounded(px(4.))
                                                    .bg(rgb(c.card_bg))
                                                    .font_family(
                                                        cx.theme().mono_font_family.clone(),
                                                    )
                                                    .text_size(px(10.))
                                                    .font_semibold()
                                                    .text_color(rgb(c.workflow_error))
                                                    .child("STDERR"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgb(c.workflow_error))
                                                    .child(self.tr(
                                                        "原始错误输出 / Traceback",
                                                        "Error stream / Traceback",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "tool-err-stderr-{message_id}"
                                            )))
                                            .max_h(px(200.))
                                            .overflow_y_scroll()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(self.ui_text(11.5))
                                            .line_height(relative(1.45))
                                            .text_color(rgb(c.text_primary))
                                            .child(gpui_kit::base::SelectableText::new(
                                                format!("tool-err-stderr-txt-{message_id}"),
                                                parsed.stderr_text.clone(),
                                            )),
                                    ),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[std::prelude::v1::test]
    fn strips_steer_prefix_and_parses_localized_system_guard_notices() {
        let (is_steer, body) = split_steer_user_prefix(
            "[Steer]: 针对问题「这张截图是哪个站点？」，请改按以下选择执行：AI生产环境",
        );
        assert!(is_steer);
        assert_eq!(
            body,
            "针对问题「这张截图是哪个站点？」，请改按以下选择执行：AI生产环境"
        );
        assert_eq!(
            split_steer_user_prefix("普通用户提问"),
            (false, "普通用户提问")
        );

        let guard_raw = "[Zero-Progress Guard] File mutation via `edit_file` oscillated back to an identical earlier content state 3 times (ping-pong edit loop). Stop toggling and verify the root cause before editing again.";
        assert!(is_system_guard_message(guard_raw));
        let notice = parse_system_guard_message(guard_raw, true).expect("guard notice");
        assert_eq!(notice.header, "系统守卫提示");
        assert_eq!(notice.badge, "零进展守卫");
        assert!(notice.body.contains("`edit_file`"));
        assert!(notice.body.contains("乒乓编辑循环"));
    }

    #[std::prelude::v1::test]
    fn formats_optional_reasoning_duration_and_localizes_english_reasoning_digests() {
        assert_eq!(format_optional_reasoning_duration(None, true), None);
        assert_eq!(format_optional_reasoning_duration(Some(0), true), None);
        assert_eq!(
            format_optional_reasoning_duration(Some(420), true).as_deref(),
            Some("<1 秒")
        );
        assert_eq!(
            format_optional_reasoning_duration(Some(1_900), true).as_deref(),
            Some("2 秒")
        );
        assert_eq!(
            format_optional_reasoning_duration(Some(22_100), true).as_deref(),
            Some("22 秒")
        );
        assert_eq!(
            format_optional_reasoning_duration(Some(75_000), true).as_deref(),
            Some("1 分 15 秒")
        );

        let ws = Path::new("/workspace/demo");
        let d1 = present_collapsed_reasoning_digest(
            "User confirmed AI生产环境. Also fix issues:",
            None,
            ws,
            true,
            48,
        )
        .unwrap();
        assert!(d1.is_english_source);
        assert!(d1.summary.contains("确认环境与前置选项"));

        let d2 = present_collapsed_reasoning_digest(
            "Clone OK. HEAD b39aa55 (2026-12-25 12:37:59 +0800)",
            None,
            ws,
            true,
            48,
        )
        .unwrap();
        assert_eq!(d2.summary, "已完成仓库克隆并核对当前提交版本");
        assert!(d2.is_english_source);

        let d3 = present_collapsed_reasoning_digest(
            "## 核对导出面板交互状态\n检查按钮禁用条件",
            None,
            ws,
            true,
            48,
        )
        .unwrap();
        assert_eq!(d3.summary, "核对导出面板交互状态");
        assert!(!d3.is_english_source);
    }

    #[std::prelude::v1::test]
    fn compacts_workspace_and_temp_absolute_paths_without_leaking_username() {
        let ws_win = Path::new(r"C:\Users\27852\Desktop\project-a");
        let inside = format_tool_path_for_display(
            r"C:\Users\27852\Desktop\project-a\src\components\Panel.svelte",
            ws_win,
        );
        assert_eq!(inside.inline_display, "src/components/Panel.svelte");
        assert_eq!(inside.copy_path, "src/components/Panel.svelte");

        let temp_outside = format_tool_path_for_display(
            "C:/Users/27852/AppData/Local/Temp/repo-main/app/web/src/components/case-workspace/CaseReportExportPanel.svelte",
            ws_win,
        );
        assert!(!temp_outside.inline_display.contains("27852"));
        assert!(!temp_outside.inline_display.contains("AppData"));
        assert_eq!(
            temp_outside.inline_display,
            "repo-main/…/case-workspace/CaseReportExportPanel.svelte"
        );
        assert_eq!(
            crate::brand_icons::split_display_path(&temp_outside.inline_display),
            (
                "CaseReportExportPanel.svelte",
                Some("repo-main/…/case-workspace")
            )
        );
    }

    #[std::prelude::v1::test]
    fn parses_structured_python_traceback_timeout_and_workspace_escape_errors() {
        let ws = Path::new(r"C:\Users\27852\Desktop\work");
        let traceback_raw = "Error: [stderr]: Traceback (most recent call last):\n  File \"<stdin>\", line 9, in <module>\nAttributeError: 'CompletedProcess' object has no attribute 'code'\n\n[process exited with code 1]";
        let parsed = parse_structured_tool_error("bash", traceback_raw, ws, true);
        assert!(parsed.headline.contains("Python AttributeError"));
        assert_eq!(parsed.exit_code, Some(1));
        assert_eq!(
            parsed.key_error_line.as_deref(),
            Some("AttributeError: 'CompletedProcess' object has no attribute 'code'")
        );
        assert!(parsed.stdout_text.is_empty());
        assert!(parsed.stderr_text.contains("Traceback"));

        let timeout_legacy = "Error: Command timed out after 150 seconds (do not retry the identical broad scan or monolithic script; narrow the target path/filter or split into smaller steps)";
        let p_timeout = parse_structured_tool_error("bash", timeout_legacy, ws, true);
        assert_eq!(p_timeout.headline, "命令执行超时（已超过 150 秒限制）");
        assert_eq!(p_timeout.app_hints.len(), 1);
        assert!(p_timeout.app_hints[0].contains("缩小目标路径"));
        assert!(!p_timeout.stderr_text.contains("do not retry"));

        let escape_raw = r"Error: Path escapes the workspace: C:\Users\27852\AppData\Local\Temp\repo-main\app\web\src\components\case-workspace\CaseReportExportPanel.svelte";
        let p_escape = parse_structured_tool_error("read_file", escape_raw, ws, true);
        assert!(p_escape.headline.contains("超出当前工作区范围"));
        let ref_path = p_escape.referenced_path.expect("referenced path");
        assert!(!ref_path.readable_full_path.contains("27852"));
        assert!(ref_path
            .readable_full_path
            .ends_with("CaseReportExportPanel.svelte"));
    }

    #[std::prelude::v1::test]
    fn typed_message_semantic_kinds_render_without_leaking_protocol_tags_in_chinese() {
        let steer = Message::steer_user("改用内网网关重试");
        assert_eq!(
            steer.effective_semantic_kind(),
            cnx_runtime::MessageSemanticKind::SteerInstruction
        );
        let (is_steer, clean_steer) = steer.split_steer_body();
        assert!(is_steer);
        assert_eq!(clean_steer, "改用内网网关重试");
        assert!(!clean_steer.contains("[Steer]"));

        for (kind, expected_badge) in [
            (cnx_runtime::SystemGuardKind::ZeroProgress, "无进展循环拦截"),
            (cnx_runtime::SystemGuardKind::DoomLoop, "连续失败熔断"),
            (cnx_runtime::SystemGuardKind::BudgetCap, "会话预算上限"),
            (cnx_runtime::SystemGuardKind::PersistentGoal, "持续目标推进"),
        ] {
            let msg = Message::system_guard(kind, "工具执行已按安全策略暂停");
            let notice = resolve_system_guard_for_message(&msg, true)
                .expect("typed system guard must resolve without string prefix");
            assert_eq!(notice.badge, expected_badge);
            assert!(!notice.header.contains("Guard"));
            assert!(
                !notice.body.contains('['),
                "leaked bracket tag: {}",
                notice.body
            );
        }

        let ws = Path::new(r"D:\work\anyong-repo");
        let disp = format_tool_path_for_display(
            r"\\?\D:\work\anyong-repo\crates\cnx-desktop\src\main.rs",
            ws,
        );
        assert!(!disp.inline_display.contains(r"\\?\"));
        assert!(!disp.readable_full_path.contains(r"\\?\"));
    }

    #[std::prelude::v1::test]
    fn missing_git_python_winerror2_renders_install_guidance_instead_of_generic_script_retry() {
        let ws = Path::new(r"D:\AppData\Codex Native");
        let raw = format!(
            "[stderr]: Traceback (most recent call last):\n  File \"D:\\AppData\\Codex Native\\status_check6.py\", line 34, in <module>\n    r2 = subprocess.run([GIT, '-C', REPO, 'log', '-1', '--format=%ci %s', 'FETCH_HEAD'], capture_output=True)\nFileNotFoundError: [WinError 2] 系统找不到指定的文件。\n{}\n[process exited with code 1]",
            cnx_protocol::git_env::format_missing_git_hint_line()
        );
        let parsed_zh = parse_structured_tool_error("bash", &raw, ws, true);
        assert_eq!(
            parsed_zh.headline,
            "本机未安装 Git（无法执行 git 命令或脚本子进程）"
        );
        assert!(
            parsed_zh
                .impact_note
                .contains(cnx_protocol::git_env::git_install_command_for_current_os()),
            "impact_note missing install command: {}",
            parsed_zh.impact_note
        );
        assert!(!parsed_zh.app_hints.is_empty());
        assert_eq!(parsed_zh.exit_code, Some(1));
    }

    #[std::prelude::v1::test]
    fn strip_prefix_path_insensitive_never_panics_when_base_len_lands_inside_cjk_char_ji() {
        // `D:/AI-test` is 10 bytes; in the CJK target path, the 3-byte character at bytes 9..12 straddles byte 10.
        let ws = Path::new(r"D:\AI-test");
        for p in [
            r"D:\工作记录\report.md",
            r"D:\测试笔记\notes.txt",
            r"C:\Users\欢喜\Desktop\会议记录.docx",
        ] {
            let formatted = format_tool_path_for_display(p, ws);
            assert!(!formatted.inline_display.is_empty());
            assert!(!formatted.readable_full_path.is_empty());
        }
    }
}
