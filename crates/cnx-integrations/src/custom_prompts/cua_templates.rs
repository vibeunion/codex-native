//! Built-in Cua 2.0 cross-application desktop automation slash prompt templates.
//!
//! Orchestrates the canonical Cua 2.0 zero-focus desktop pipeline:
//! `list_windows` -> `get_window_state(include_screenshot=false)` -> `set_value` -> `invoke_menu` -> `verify_state`.

use super::{
    extract_template_variables, project_prompts_dir, render_prompt_template, CustomPromptTemplate,
};
use anyhow::Result;
use cnx_tools::workspace_context::ProfileSource;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Skill identifier automatically attached when expanding Cua 2.0 slash prompt templates.
pub const CUA_COMPUTER_USE_SKILL_ID: &str = "computer-use-cua";

/// Maps `/cua <subcommand>` shorthand tokens to their canonical template slug.
pub fn resolve_cua_subcommand_slug(raw: &str) -> Option<&'static str> {
    match raw
        .trim()
        .trim_start_matches('/')
        .to_ascii_lowercase()
        .as_str()
    {
        "bridge" | "handoff" | "cua-bridge" => Some("cua-bridge"),
        "form-fill" | "form_fill" | "fill" | "cua-form-fill" => Some("cua-form-fill"),
        "menu-flow" | "menu_flow" | "menu" | "cua-menu-flow" => Some("cua-menu-flow"),
        "sync-check" | "sync_check" | "sync" | "audit" | "cua-sync-check" => Some("cua-sync-check"),
        _ => None,
    }
}

/// Returns the built-in Cua 2.0 cross-application desktop automation slash prompt templates.
pub fn builtin_cua_prompt_templates() -> Vec<CustomPromptTemplate> {
    vec![
        CustomPromptTemplate {
            name: "cua-bridge".to_string(),
            description: "Cua 2.0 cross-app bridge: source get_window_state extract -> target background set_value -> invoke_menu -> verify_state".to_string(),
            description_zh: "Cua 2.0 跨应用数据桥接：源应用 get_window_state 提取 → 目标应用后台 set_value 回填 → invoke_menu 提交 → verify_state 断言".to_string(),
            description_en: "Cua 2.0 cross-app bridge: source get_window_state extract -> target background set_value -> invoke_menu commit -> verify_state".to_string(),
            body: r#"[Cua 2.0 Cross-App Desktop Automation — Bridge & Handoff]
Target Workflow:
- Source Application: {{source_app}}
- Target Application: {{target_app}}
- Target Commit Menu Path: {{menu_path}}
- Expected Terminal State: {{expected_state}}
- Task Instructions: $ARGUMENTS

Execute this cross-application handoff strictly via the Cua 2.0 structured zero-focus pipeline (prefer `mcp__cua-driver__*` tools when connected; otherwise use built-in `desktop` actions with identical semantics):

1. **Discover Windows & Source Snapshot (`list_windows` -> `get_window_state`)**:
   - Call `list_windows` (or `mcp__cua-driver__list_apps`) to resolve `pid` and `window_id` for `{{source_app}}` and `{{target_app}}` (launch via `launch_app` only if a required app is not running).
   - Call `get_window_state(pid=<source_pid>, include_screenshot=false)` to read the structured AX/UIA accessibility tree of `{{source_app}}` and extract the requested source payload. Escalate to `include_screenshot=true` (or `ocr`) only if `get_window_state` reports 0 actionable nodes on a custom GPU canvas.

2. **Target Snapshot & Fail-Closed Token Binding (`get_window_state`)**:
   - Call `get_window_state(pid=<target_pid>, include_screenshot=false)` on `{{target_app}}` to mint fresh snapshot-bound `element_token` handles (`sXXXXXXXX:N`).
   - Never reuse stale `element_token` handles from an earlier snapshot or another window.

3. **Zero-Focus Background Value Write (`set_value`)**:
   - Write the extracted/transformed payload into each target field in `{{target_app}}` using `set_value(pid=<target_pid>, app="{{target_app}}", element_token="<fresh_token>", value="<payload>", background=true)`.
   - Inspect `ActuatorReceipt` (`verified_readback` / `actual_value`) on every write; fall back to `click(element_token=..., background=true)` + `type_text(..., background=true)` only if a custom control rejects direct AXValue / UIValuePattern assignment.

4. **Native Menu Commit (`invoke_menu`)**:
   - Trigger `{{menu_path}}` on `{{target_app}}` via `invoke_menu(pid=<target_pid>, app="{{target_app}}", menu_path="{{menu_path}}")` without moving the physical cursor.
   - If the menu opens a modal sheet or save dialog, immediately re-call `get_window_state(pid=<target_pid>, include_screenshot=false)` to bind fresh dialog `element_token` handles before confirming.

5. **Post-Action State Assertion (`verify_state`)**:
   - Run `verify_state(pid=<target_pid>, app="{{target_app}}", expected_text="{{expected_state}}")` (and `expected_value` where applicable) to verify completion.
   - Report a concise execution receipt listing `source_pid`, `target_pid`, snapshot IDs, `element_token` handles actuated, `ActuatorReceipt` readback status, and `verify_state` result."#
                .to_string(),
            source: ProfileSource::User,
            path: PathBuf::new(),
        },
        CustomPromptTemplate {
            name: "cua-form-fill".to_string(),
            description: "Cua 2.0 zero-focus form fill: get_window_state tokens -> multi-field set_value readback -> invoke_menu submit -> verify_state".to_string(),
            description_zh: "Cua 2.0 后台无焦点表单批量填充：get_window_state 绑定令牌 → 多字段 set_value 回读校验 → invoke_menu 提交 → verify_state".to_string(),
            description_en: "Cua 2.0 zero-focus form fill: get_window_state tokens -> multi-field set_value readback -> invoke_menu submit -> verify_state".to_string(),
            body: r#"[Cua 2.0 Desktop Automation — Zero-Focus Multi-Field Form Fill]
Target Parameters:
- Target Application: {{target_app}}
- Field Assignments (`field=value;...` or structured spec): {{fields_spec}}
- Submit / Save Menu Path: {{menu_path}}
- Expected Post-Submit State: {{expected_state}}
- Additional Context: $ARGUMENTS

Execute zero-focus background form population strictly following Cua 2.0 discipline (via `mcp__cua-driver__*` if active, or built-in `desktop`):

1. **Snapshot Target Form (`list_windows` -> `get_window_state`)**:
   - Resolve `pid` for `{{target_app}}` via `list_windows`, then call `get_window_state(pid=<target_pid>, include_screenshot=false)` to obtain all form controls and their snapshot-bound `element_token` handles (`sXXXXXXXX:N`).
   - Match every requested field in `{{fields_spec}}` to its exact `role`, `name`, and fresh `element_token`. If any required field is off-screen, scroll via `scroll(background=true)` and immediately refresh `get_window_state` to obtain updated tokens.

2. **Batch / Sequential `set_value` with Readback Verification**:
   - Populate each matched control via `set_value(pid=<target_pid>, app="{{target_app}}", element_token="<token>", value="<field_value>", background=true)` (or group independent writes inside `run_steps` with `background=true`).
   - Verify every `ActuatorReceipt` confirms readback parity before submitting. If a dropdown/checkbox requires selection rather than text value write, use `click(element_token="<token>", background=true)` and refresh `get_window_state` before continuing.

3. **Menu Commit (`invoke_menu`)**:
   - Commit or save the form via `invoke_menu(pid=<target_pid>, app="{{target_app}}", menu_path="{{menu_path}}")` without stealing foreground focus.

4. **Terminal Assertion (`verify_state`)**:
   - Assert final state with `verify_state(pid=<target_pid>, app="{{target_app}}", expected_text="{{expected_state}}")` (plus `expected_value` on key fields if the form remains visible) and output a field-by-field receipt table."#
                .to_string(),
            source: ProfileSource::User,
            path: PathBuf::new(),
        },
        CustomPromptTemplate {
            name: "cua-menu-flow".to_string(),
            description: "Cua 2.0 multi-app native menu pipeline: get_window_state -> invoke_menu -> dialog re-snapshot set_value -> verify_state".to_string(),
            description_zh: "Cua 2.0 跨窗口原生菜单流水线：多应用 get_window_state → invoke_menu 菜单触发 → 弹窗刷新快照 set_value → verify_state".to_string(),
            description_en: "Cua 2.0 multi-app native menu pipeline: get_window_state -> invoke_menu -> dialog re-snapshot set_value -> verify_state".to_string(),
            body: r#"[Cua 2.0 Cross-App Desktop Automation — Native Menu Pipeline & Modal Dialog Handoff]
Pipeline Specification:
- Source Application: {{source_app}}
- Source Menu Path: {{source_menu}}
- Modal / Dialog Input Value (file path, title, or parameter): {{dialog_value}}
- Destination Application: {{target_app}}
- Destination Menu Path: {{target_menu}}
- Expected Terminal State: {{expected_state}}
- Extra Notes: $ARGUMENTS

Run this multi-application menu workflow without moving the physical cursor (preferring `mcp__cua-driver__*` when active, otherwise built-in `desktop`):

1. **Source App Inspection & Menu Invocation (`get_window_state` -> `invoke_menu`)**:
   - Resolve `source_pid` and `target_pid` via `list_windows`.
   - Call `get_window_state(pid=<source_pid>, include_screenshot=false)` to confirm `{{source_app}}` readiness, then execute `invoke_menu(pid=<source_pid>, app="{{source_app}}", menu_path="{{source_menu}}")`.

2. **Modal / Sheet Re-Snapshot & `set_value` (`get_window_state` -> `set_value`)**:
   - Whenever `invoke_menu` spawns an Export / Save / Open / Parameter sheet or dialog, immediately call `get_window_state(pid=<source_pid>, include_screenshot=false)` so stale pre-dialog tokens are discarded and fresh dialog `element_token` handles (`sXXXXXXXX:N`) are issued.
   - If `{{dialog_value}}` applies, write it via `set_value(pid=<source_pid>, element_token="<dialog_input_token>", value="{{dialog_value}}", background=true)` and confirm the dialog button via `click(element_token="<confirm_button_token>", background=true)`.
   - Call `verify_state(pid=<source_pid>, absent_text="Cancel")` (or check sheet dismissal) to ensure the modal closed cleanly.

3. **Destination App Menu & Handoff (`get_window_state` -> `invoke_menu` -> `set_value`)**:
   - Snapshot `{{target_app}}` via `get_window_state(pid=<target_pid>, include_screenshot=false)`, execute `invoke_menu(pid=<target_pid>, app="{{target_app}}", menu_path="{{target_menu}}")`, and if a destination dialog or editor appears, refresh `get_window_state` and populate `{{dialog_value}}` via `set_value(..., background=true)`.

4. **End-to-End Verification (`verify_state`)**:
   - Run `verify_state(pid=<target_pid>, app="{{target_app}}", expected_text="{{expected_state}}")` and summarize every stage's `pid`, menu path, snapshot ID, and verification outcome."#
                .to_string(),
            source: ProfileSource::User,
            path: PathBuf::new(),
        },
        CustomPromptTemplate {
            name: "cua-sync-check".to_string(),
            description: "Cua 2.0 dual-app state audit & auto-reconcile: get_window_state diff -> set_value + invoke_menu fix -> verify_state receipt".to_string(),
            description_zh: "Cua 2.0 双应用状态对账与自动修正：双端 get_window_state 结构化比对 → 差异项 set_value + invoke_menu 修正 → verify_state 回执".to_string(),
            description_en: "Cua 2.0 dual-app state audit & auto-reconcile: get_window_state diff -> set_value + invoke_menu fix -> verify_state receipt".to_string(),
            body: r#"[Cua 2.0 Cross-App Desktop Automation — Dual-App State Audit & Auto-Reconciliation]
Audit Scope:
- Authoritative Source Application: {{source_app}}
- Target Application to Reconcile: {{target_app}}
- Target Save / Commit Menu Path: {{reconcile_menu}}
- Expected Post-Reconcile State: {{expected_state}}
- Reconciliation Rules: $ARGUMENTS

Perform a structured dual-application audit and zero-focus reconciliation using Cua 2.0 primitives (`mcp__cua-driver__*` or built-in `desktop`):

1. **Dual Structured Snapshots (`list_windows` -> `get_window_state`)**:
   - Resolve `source_pid` (`{{source_app}}`) and `target_pid` (`{{target_app}}`) via `list_windows`.
   - Call `get_window_state(pid=<source_pid>, include_screenshot=false)` and `get_window_state(pid=<target_pid>, include_screenshot=false)` to capture both structured AX/UIA trees and `target_pid` `element_token` handles (`sXXXXXXXX:N`). Use `include_screenshot=true` only if either window exposes 0 AX/UIA nodes.

2. **Field-Level Diff & Conditional Zero-Focus Reconciliation (`set_value` + `invoke_menu`)**:
   - Compare key fields, labels, and control values between `{{source_app}}` and `{{target_app}}`.
   - If all fields already match, skip mutation and proceed directly to step 3.
   - For each mismatched field in `{{target_app}}`, write the authoritative value via `set_value(pid=<target_pid>, app="{{target_app}}", element_token="<fresh_target_token>", value="<authoritative_val>", background=true)` verifying `ActuatorReceipt` readback, then commit via `invoke_menu(pid=<target_pid>, app="{{target_app}}", menu_path="{{reconcile_menu}}")`.

3. **Post-Reconcile Verification (`verify_state`)**:
   - Call `verify_state(pid=<target_pid>, app="{{target_app}}", expected_text="{{expected_state}}")` (and `expected_value` for updated controls).
   - Output a Markdown reconciliation table with columns: `Field`, `Source ({{source_app}})`, `Target Before`, `Target After`, `element_token`, and `verify_state`."#
                .to_string(),
            source: ProfileSource::User,
            path: PathBuf::new(),
        },
    ]
}

fn split_shell_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None => {
                if ch.is_whitespace() {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                } else if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else {
                    cur.push(ch);
                }
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Expands a template supporting both `key="value"` (`{{var}}`) bindings and freeform `$ARGUMENTS`.
pub(super) fn expand_structured_or_plain_template(body: &str, arguments: &str) -> String {
    let args = arguments.trim();
    let declared_vars = extract_template_variables(body);
    if declared_vars.is_empty() {
        return if body.contains("$ARGUMENTS") {
            body.replace("$ARGUMENTS", args)
        } else if args.is_empty() {
            body.to_string()
        } else {
            format!("{}\n\n{args}", body.trim_end())
        };
    }

    let mut kv_map: HashMap<String, String> = HashMap::new();
    let mut freeform_tokens: Vec<String> = Vec::new();

    for tok in split_shell_tokens(args) {
        if let Some((raw_k, raw_v)) = tok.split_once('=') {
            let k_clean = raw_k.trim();
            if let Some(canonical) = declared_vars
                .iter()
                .find(|v| v.eq_ignore_ascii_case(k_clean))
            {
                let v_clean = raw_v.trim();
                if !v_clean.is_empty() {
                    kv_map.insert(canonical.clone(), v_clean.to_string());
                    continue;
                }
            }
        }
        freeform_tokens.push(tok);
    }

    let freeform = freeform_tokens.join(" ");
    for var in &declared_vars {
        if !kv_map.contains_key(var) {
            let fallback = if !freeform.is_empty() {
                format!("<infer `{var}` from Task Instructions>")
            } else {
                format!("<auto-detect `{var}` from active windows>")
            };
            kv_map.insert(var.clone(), fallback);
        }
    }

    let rendered = render_prompt_template(body, &kv_map);
    let effective_args = if !freeform.is_empty() {
        freeform.as_str()
    } else if !args.is_empty() {
        "Execute using the bound template parameters above."
    } else {
        "Inspect active windows and execute safely."
    };

    if rendered.contains("$ARGUMENTS") {
        rendered.replace("$ARGUMENTS", effective_args)
    } else if !freeform.is_empty() {
        format!("{}\n\n{freeform}", rendered.trim_end())
    } else {
        rendered
    }
}

/// Writes any missing built-in Cua 2.0 templates into `<workspace>/.codex/prompts/cua-*.md`
/// so a project can customize and version-control them without clobbering existing edits.
pub fn install_builtin_cua_prompts(workspace_dir: &Path) -> Result<Vec<PathBuf>> {
    let dir = project_prompts_dir(workspace_dir);
    let canon_ws = std::fs::canonicalize(workspace_dir)?;
    std::fs::create_dir_all(&dir)?;
    anyhow::ensure!(
        !std::fs::symlink_metadata(&dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
            && std::fs::canonicalize(&dir)?.starts_with(&canon_ws),
        "Prompts directory escapes workspace"
    );

    let mut written = Vec::new();
    for tmpl in builtin_cua_prompt_templates() {
        let path = dir.join(format!("{}.md", tmpl.name));
        if path.exists() {
            continue;
        }
        let esc = |s: &str| s.trim().replace('\n', " ").replace('"', "\\\"");
        let content = format!(
            "---\ndescription: \"{}\"\ndescription_zh: \"{}\"\ndescription_en: \"{}\"\n---\n\n{}\n",
            esc(&tmpl.description),
            esc(&tmpl.description_zh),
            esc(&tmpl.description_en),
            tmpl.body.trim()
        );
        let nonce: u64 = rand::random();
        let stage = dir.join(format!(
            ".tmp-{}-{}-{nonce:016x}",
            tmpl.name,
            std::process::id()
        ));
        let res = (|| -> Result<()> {
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&stage)?;
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
            Ok(())
        })();
        if let Err(err) = res {
            let _ = std::fs::remove_file(&stage);
            return Err(err);
        }
        std::fs::rename(&stage, &path)?;
        written.push(path);
    }
    Ok(written)
}

/// Formats a bilingual Markdown catalog of the Cua 2.0 cross-app slash prompt templates.
pub fn format_cua_templates_catalog_markdown(chinese: bool) -> String {
    let mut lines = Vec::new();
    if chinese {
        lines.push("### Cua 2.0 跨应用桌面自动化斜杠命令模板 (`/cua`)".to_string());
        lines.push(
            "所有模板均基于 **`list_windows` → `get_window_state(include_screenshot=false)` → `set_value` → `invoke_menu` → `verify_state`** 零抢焦点流水线编排，并自动挂载 `$computer-use-cua` 技能："
                .to_string(),
        );
        lines.push(String::new());
        for tmpl in builtin_cua_prompt_templates() {
            let vars = extract_template_variables(&tmpl.body);
            let var_badges = vars
                .iter()
                .map(|v| format!("`{v}=...`"))
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(format!(
                "- **`/{}`** — {}\n  - 参数: {}",
                tmpl.name,
                tmpl.localized_description(true),
                var_badges
            ));
        }
        lines.push(String::new());
        lines.push("**快捷调用方式**：".to_string());
        lines.push(
            "- 结构化键值调用：`/cua-bridge source_app=\"Notes\" target_app=\"Slack\" menu_path=\"File > Save\" expected_state=\"Saved\" 同步今日会议纪要`"
                .to_string(),
        );
        lines.push(
            "- 自然语言直呼：`/cua-form-fill 把当前发布参数填进 Linear 新建窗口并保存`（桌面端不带参数执行 `/cua bridge` 可直接打开可视化变量填充栏）"
                .to_string(),
        );
        lines.push(
            "- 导出至当前项目自定义定制：`/cua install`（生成 `.codex/prompts/cua-*.md`）"
                .to_string(),
        );
    } else {
        lines.push("### Cua 2.0 Cross-App Desktop Automation Slash Templates (`/cua`)".to_string());
        lines.push(
            "All templates enforce the **`list_windows` -> `get_window_state(include_screenshot=false)` -> `set_value` -> `invoke_menu` -> `verify_state`** zero-focus pipeline and auto-attach `$computer-use-cua`:"
                .to_string(),
        );
        lines.push(String::new());
        for tmpl in builtin_cua_prompt_templates() {
            let vars = extract_template_variables(&tmpl.body);
            let var_badges = vars
                .iter()
                .map(|v| format!("`{v}=...`"))
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(format!(
                "- **`/{}`** — {}\n  - Variables: {}",
                tmpl.name,
                tmpl.localized_description(false),
                var_badges
            ));
        }
        lines.push(String::new());
        lines.push("**Quick Invocation**:".to_string());
        lines.push(
            "- Key-value binding: `/cua-bridge source_app=\"Notes\" target_app=\"Slack\" menu_path=\"File > Save\" expected_state=\"Saved\" Sync standup notes`"
                .to_string(),
        );
        lines.push(
            "- Natural language or interactive form: `/cua bridge` (opens variable input bar in Desktop) or `/cua-form-fill Populate release metadata in TextEdit and save`"
                .to_string(),
        );
        lines.push(
            "- Materialize into workspace for customization: `/cua install` (writes `.codex/prompts/cua-*.md`)"
                .to_string(),
        );
    }
    lines.join("\n")
}
