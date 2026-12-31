use super::*;
use cnx_runtime::mcp::{builtin_presets, McpConfigDiagnostic, McpServerConfig, McpServerStatus};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;

const MCP_NAV_CATALOG: &str = "+catalog";

fn normalize_mcp_error_chunk(raw: &str) -> String {
    // Normalize volatile parts (PIDs, addresses, stack frame offsets) so identical
    // retry failures dedupe to a single chunk.
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '0' && chars.peek() == Some(&'x') {
            out.push_str("0x");
            chars.next();
            while let Some(&next) = chars.peek() {
                if next.is_ascii_hexdigit() {
                    chars.next();
                } else {
                    break;
                }
            }
            continue;
        }
        if ch == '[' {
            let mut digits = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_ascii_digit() {
                    digits.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if !digits.is_empty() && chars.peek() == Some(&']') {
                chars.next();
                out.push_str("[PID]");
                continue;
            }
            out.push('[');
            out.push_str(&digits);
            continue;
        }
        out.push(ch);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn dedupe_mcp_error_text(raw: &str) -> String {
    let needles = [" | stderr: ", "\nstderr:", "cmd.exe["];
    let mut chunks: Vec<String> = Vec::new();
    let mut rest = raw;
    loop {
        let mut next_pos: Option<(usize, usize)> = None;
        for needle in needles {
            if let Some(pos) = rest.find(needle) {
                if pos > 0 && next_pos.is_none_or(|(p, _)| pos < p) {
                    next_pos = Some((pos, needle.len()));
                }
            }
        }
        match next_pos {
            Some((pos, _)) => {
                chunks.push(rest[..pos].to_string());
                rest = &rest[pos..];
            }
            None => {
                chunks.push(rest.to_string());
                break;
            }
        }
    }
    let mut unique: Vec<(String, String, usize)> = Vec::new();
    for chunk in chunks {
        let trimmed = chunk.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_mcp_error_chunk(trimmed);
        if let Some((_, _, count)) = unique.iter_mut().find(|(existing, _, _)| *existing == norm) {
            *count += 1;
        } else {
            unique.push((norm, trimmed.to_string(), 1));
        }
    }
    let mut out = String::new();
    for (idx, (_, text, count)) in unique.into_iter().enumerate() {
        if idx > 0 {
            out.push_str("\n");
        }
        out.push_str(&text);
        if count > 1 {
            out.push_str(&format!(
                "\n(同一错误重复出现 {count} 次 / repeated {count} times)"
            ));
        }
    }
    out
}

fn mcp_error_key_line(raw: &str) -> Option<String> {
    let keys = [
        "assertion failed",
        "fatal",
        "panic",
        "error:",
        "not found",
        "enoent",
        "cannot ",
        "failed to ",
    ];
    raw.lines()
        .map(str::trim)
        .find(|line| {
            !line.is_empty()
                && !line.starts_with("class ")
                && keys
                    .iter()
                    .any(|needle| line.to_ascii_lowercase().contains(needle))
        })
        .or_else(|| raw.lines().map(str::trim).find(|line| !line.is_empty()))
        .map(|line| line.chars().take(180).collect())
}

fn collect_server_config_issues(
    preset: &McpServerConfig,
    status: &McpServerStatus,
) -> Vec<McpConfigDiagnostic> {
    match status {
        McpServerStatus::InvalidConfig(issues) if !issues.is_empty() => issues.clone(),
        _ => preset.config_issues.clone(),
    }
}

fn transport_short_tag(transport: cnx_runtime::mcp::McpTransport) -> &'static str {
    match transport {
        cnx_runtime::mcp::McpTransport::StreamableHttp => "HTTP",
        cnx_runtime::mcp::McpTransport::Sse => "SSE",
        cnx_runtime::mcp::McpTransport::Stdio => "Stdio",
    }
}

impl PiDesktopApp {
    pub(crate) fn remove_saved_mcp_server(&mut self, server_id: &str, cx: &mut Context<Self>) {
        self.mcp_manager.disconnect_server(server_id);
        self.preferences.mcp_servers.retain(|s| s.id != server_id);
        if self.mcp_ui.selected_mcp_nav == server_id {
            self.mcp_ui.selected_mcp_nav.clear();
        }
        self.mcp_ui.mcp_notice = if self.language == Language::Chinese {
            format!("已移除 MCP 服务配置：{server_id}")
        } else {
            format!("Removed MCP server configuration: {server_id}")
        };
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn mcp_extensions_card(
        &self,
        narrow: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let builtin_ids: HashSet<String> = builtin_presets().into_iter().map(|p| p.id).collect();
        let mut servers = builtin_presets();
        for saved_srv in &self.preferences.mcp_servers {
            if let Some(pos) = servers.iter().position(|s| s.id == saved_srv.id) {
                servers[pos] = saved_srv.clone();
            } else {
                servers.push(saved_srv.clone());
            }
        }

        let mut connected_count = 0usize;
        let mut invalid_or_err_count = 0usize;
        for srv in &servers {
            let st = self.mcp_manager.status(&srv.id);
            let issues = collect_server_config_issues(srv, &st);
            if matches!(st, McpServerStatus::Connected { .. }) {
                connected_count += 1;
            } else if !issues.is_empty()
                || matches!(
                    st,
                    McpServerStatus::InvalidConfig(_) | McpServerStatus::Error(_)
                )
            {
                invalid_or_err_count += 1;
            }
        }

        let active_nav: String = if self.mcp_ui.selected_mcp_nav == MCP_NAV_CATALOG {
            MCP_NAV_CATALOG.to_string()
        } else if !self.mcp_ui.selected_mcp_nav.is_empty()
            && servers.iter().any(|s| s.id == self.mcp_ui.selected_mcp_nav)
        {
            self.mcp_ui.selected_mcp_nav.clone()
        } else if let Some(inv) = servers.iter().find(|s| {
            let st = self.mcp_manager.status(&s.id);
            !collect_server_config_issues(s, &st).is_empty()
        }) {
            inv.id.clone()
        } else if let Some(conn) = servers.iter().find(|s| {
            matches!(
                self.mcp_manager.status(&s.id),
                McpServerStatus::Connected { .. }
            )
        }) {
            conn.id.clone()
        } else if let Some(first) = servers.first() {
            first.id.clone()
        } else {
            MCP_NAV_CATALOG.to_string()
        };

        let summary_badge = if self.language == Language::Chinese {
            if invalid_or_err_count > 0 {
                format!(
                    "已连接 {connected_count}/{} · {invalid_or_err_count} 项隔离诊断",
                    servers.len()
                )
            } else {
                format!("已连接 {connected_count}/{}", servers.len())
            }
        } else if invalid_or_err_count > 0 {
            format!(
                "{connected_count}/{} connected · {invalid_or_err_count} isolated",
                servers.len()
            )
        } else {
            format!("{connected_count}/{} connected", servers.len())
        };

        let left_rail = div()
            .flex_shrink_0()
            .when(!narrow, |d| d.w(px(216.)).border_r_1())
            .when(narrow, |d| d.w_full().border_b_1())
            .border_color(rgba(c.settings_border))
            .bg(rgba(c.card_user_bg))
            .p(px(8.))
            .v_flex()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .v_flex()
                    .gap(px(3.))
                    .children(servers.iter().map(|srv| {
                        let sid = srv.id.clone();
                        let selected = active_nav == srv.id;
                        let st = self.mcp_manager.status(&srv.id);
                        let issues = collect_server_config_issues(srv, &st);
                        let (dot_color, right_tag, right_fg) = match &st {
                            McpServerStatus::Connected { tool_count, .. } => (
                                rgb(c.accent_green),
                                format!("{tool_count}"),
                                rgb(c.accent_green),
                            ),
                            McpServerStatus::Connecting => (
                                rgb(c.workflow_active),
                                self.tr("连接中", "...").to_string(),
                                rgb(c.workflow_active),
                            ),
                            McpServerStatus::InvalidConfig(_) => (
                                rgb(c.workflow_error),
                                "strict".to_string(),
                                rgb(c.workflow_error),
                            ),
                            McpServerStatus::Error(_) => (
                                rgb(c.workflow_error),
                                "ERR".to_string(),
                                rgb(c.workflow_error),
                            ),
                            McpServerStatus::Disconnected if !issues.is_empty() => (
                                rgb(c.workflow_error),
                                "strict".to_string(),
                                rgb(c.workflow_error),
                            ),
                            McpServerStatus::Disconnected => (
                                rgba(c.foreground_subtlest),
                                transport_short_tag(srv.transport).to_string(),
                                rgba(c.foreground_subtle),
                            ),
                        };
                        div()
                            .id(SharedString::from(format!("mcp-rail-item-{}", srv.id)))
                            .cursor_pointer()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(if selected {
                                rgba(c.dock_border_active)
                            } else {
                                gpui::transparent_black().into()
                            })
                            .bg(if selected {
                                rgb(c.card_bg)
                            } else {
                                gpui::transparent_black().into()
                            })
                            .hover(|s| s.bg(rgba(c.selected)))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mcp_ui.selected_mcp_nav = sid.clone();
                                this.mcp_ui.mcp_form_open = false;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .min_w_0()
                                    .flex_1()
                                    .when(selected, |r| {
                                        r.child(
                                            div()
                                                .w(px(2.5))
                                                .h(px(14.))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(rgb(c.link)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .size(px(7.))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(dot_color),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(self.ui_text(12.5))
                                            .when(selected, |d| d.font_semibold())
                                            .when(!selected, |d| d.font_medium())
                                            .text_color(rgb(c.text_primary))
                                            .child(srv.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(rgba(c.shortcut_bg))
                                    .text_size(px(10.))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_color(right_fg)
                                    .child(right_tag),
                            )
                    })),
            )
            .child(
                div()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(rgba(c.settings_border))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        Button::new("mcp-rail-catalog-btn")
                            .ghost()
                            .small()
                            .w_full()
                            .justify_start()
                            .selected(active_nav == MCP_NAV_CATALOG)
                            .child(self.tr("+ 模板市场 / 自定义", "+ Catalog / Custom"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mcp_ui.selected_mcp_nav = MCP_NAV_CATALOG.to_string();
                                cx.notify();
                            })),
                    ),
            );

        let right_detail = if active_nav == MCP_NAV_CATALOG {
            self.render_mcp_catalog_and_custom_pane(c, cx)
        } else if let Some(preset) = servers.iter().find(|s| s.id == active_nav) {
            let is_removable = !builtin_ids.contains(&preset.id)
                && self
                    .preferences
                    .mcp_servers
                    .iter()
                    .any(|s| s.id == preset.id);
            self.render_mcp_server_detail_pane(preset, is_removable, c, cx)
        } else {
            self.render_mcp_catalog_and_custom_pane(c, cx)
        };

        div()
            .v_flex()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.card_bg))
            .overflow_hidden()
            .child(
                div()
                    .v_flex()
                    .px(px(16.))
                    .py(px(12.))
                    .gap(px(6.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(Icon::new(Glyph::Package).size(px(15.)).flex_shrink_0())
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .child(self.tr(
                                                "MCP 扩展中心",
                                                "MCP Extension Hub",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgba(if invalid_or_err_count > 0 {
                                                c.destructive_surface
                                            } else {
                                                c.card_user_bg
                                            }))
                                            .text_size(px(11.))
                                            .text_color(if invalid_or_err_count > 0 {
                                                rgb(c.workflow_error)
                                            } else {
                                                rgba(c.foreground_subtle)
                                            })
                                            .child(summary_badge),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("mcp-deferred-toggle")
                                            .ghost()
                                            .small()
                                            .selected(self.preferences.mcp_deferred_loading)
                                            .child(self.tr(
                                                "按需延迟加载",
                                                "Deferred Loading",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.preferences.mcp_deferred_loading =
                                                    !this.preferences.mcp_deferred_loading;
                                                this.mcp_ui.mcp_notice = if this
                                                    .preferences
                                                    .mcp_deferred_loading
                                                {
                                                    if this.language == Language::Chinese {
                                                        format!(
                                                            "已开启按需延迟加载（超过 {} 个 MCP 工具时改用 mcp_search_tools 按需激活）",
                                                            cnx_runtime::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD
                                                        )
                                                    } else {
                                                        format!(
                                                            "Deferred MCP discovery enabled (uses mcp_search_tools above {} tools)",
                                                            cnx_runtime::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD
                                                        )
                                                    }
                                                } else {
                                                    this.tr(
                                                        "已关闭按需延迟加载：全量注入所有已连接 MCP 工具",
                                                        "Deferred MCP discovery disabled: all connected MCP tools injected upfront",
                                                    )
                                                    .into()
                                                };
                                                this.persist_active_session();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-import-codex")
                                            .ghost()
                                            .small()
                                            .tooltip("~/.codex & Antigravity ~/.gemini")
                                            .child(self.tr(
                                                "导入 ~/.codex & ~/.gemini",
                                                "Import ~/.codex & ~/.gemini",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_codex_mcp_servers(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-server-copy-config")
                                            .ghost()
                                            .small()
                                            .tooltip("cnx-cli mcp-server")
                                            .child(self.tr("暴露为 MCP Server", "Expose Server"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let exe = std::env::current_exe()
                                                    .ok()
                                                    .and_then(|p| {
                                                        p.parent().map(|dir| dir.join("cnx-cli"))
                                                    })
                                                    .filter(|p| p.exists())
                                                    .map(|p| p.display().to_string())
                                                    .unwrap_or_else(|| "cnx-cli".to_string());
                                                let snippet = serde_json::json!({
                                                    "mcpServers": {
                                                        "codex-native": {
                                                            "command": exe,
                                                            "args": ["mcp-server"]
                                                        }
                                                    }
                                                });
                                                if let Ok(pretty) =
                                                    serde_json::to_string_pretty(&snippet)
                                                {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(pretty),
                                                    );
                                                    this.mcp_ui.mcp_notice = this
                                                        .tr(
                                                            "已复制 codex-native MCP Server 配置 JSON 到剪贴板。",
                                                            "Copied codex-native MCP Server JSON config to clipboard.",
                                                        )
                                                        .to_string();
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-add-custom-toggle")
                                            .secondary()
                                            .small()
                                            .selected(active_nav == MCP_NAV_CATALOG)
                                            .child(self.tr("+ 新增 / 市场", "+ Add / Catalog"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.mcp_ui.selected_mcp_nav =
                                                    MCP_NAV_CATALOG.to_string();
                                                this.mcp_ui.mcp_form_open = true;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when(
                        !self.mcp_ui.mcp_notice.is_empty()
                            && !(self.mcp_ui.mcp_notice.contains("正在重新连接")
                                && servers.iter().any(|s| {
                                    s.id == active_nav
                                        && matches!(
                                            self.mcp_manager.status(&s.id),
                                            McpServerStatus::Error(_)
                                                | McpServerStatus::Connected { .. }
                                        )
                                })),
                        |col| {
                            col.child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgb(c.link))
                                    .child(self.mcp_ui.mcp_notice.clone()),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .w_full()
                    .when(!narrow, |d| d.min_h(px(360.)).h_flex().items_stretch())
                    .when(narrow, |d| d.v_flex())
                    .child(left_rail)
                    .child(div().flex_1().min_w_0().child(right_detail)),
            )
    }

    fn render_mcp_server_detail_pane(
        &self,
        preset: &McpServerConfig,
        is_removable: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = self.mcp_manager.status(&preset.id);
        let config_issues = collect_server_config_issues(preset, &status);
        let has_strict_issues = !config_issues.is_empty();
        let (badge_label, badge_bg, badge_fg, is_connected, is_connecting) = match &status {
            McpServerStatus::Disconnected if has_strict_issues => (
                self.tr("配置阻断 (.strict())", "Invalid Config (.strict())")
                    .to_string(),
                c.destructive_surface,
                c.workflow_error,
                false,
                false,
            ),
            McpServerStatus::Disconnected => (
                self.tr("未挂载", "Not mounted").to_string(),
                c.shortcut_bg,
                c.shortcut_foreground,
                false,
                false,
            ),
            McpServerStatus::Connecting => (
                self.tr("连接中...", "Connecting...").to_string(),
                c.shortcut_bg,
                c.workflow_active,
                false,
                true,
            ),
            McpServerStatus::Connected {
                tool_count,
                resources,
                prompts,
                ..
            } => {
                let mut parts = vec![format!("{tool_count} tools")];
                if !resources.is_empty() {
                    parts.push(format!("{} res", resources.len()));
                }
                if !prompts.is_empty() {
                    parts.push(format!("{} prompts", prompts.len()));
                }
                (
                    format!("{} ({})", self.tr("已连接", "Connected"), parts.join(" · ")),
                    c.card_user_bg,
                    c.accent_green,
                    true,
                    false,
                )
            }
            McpServerStatus::InvalidConfig(issues) => (
                if self.language == Language::Chinese {
                    format!("配置隔离 ({} 处字段异常)", issues.len())
                } else {
                    format!("Isolated ({} invalid fields)", issues.len())
                },
                c.destructive_surface,
                c.workflow_error,
                false,
                false,
            ),
            McpServerStatus::Error(_) => (
                self.tr("连接失败", "Connection Error").to_string(),
                c.destructive_surface,
                c.workflow_error,
                false,
                false,
            ),
        };

        let (connected_tools, connected_resources, connected_prompts) = match &status {
            McpServerStatus::Connected {
                tools,
                resources,
                prompts,
                ..
            } => (tools.clone(), resources.clone(), prompts.clone()),
            _ => (Vec::new(), Vec::new(), Vec::new()),
        };

        let needs_oauth = matches!(
            preset.transport,
            cnx_runtime::mcp::McpTransport::StreamableHttp | cnx_runtime::mcp::McpTransport::Sse
        ) && (preset.oauth.is_some()
            || matches!(
                &status,
                McpServerStatus::Error(err) if err.contains("OAuth") || err.contains("401")
            ));

        let approval_badge = preset.default_tools_approval_mode.map(|mode| match mode {
            cnx_runtime::mcp::McpToolApprovalMode::Approve => "Auto",
            cnx_runtime::mcp::McpToolApprovalMode::Prompt => "Prompt",
            cnx_runtime::mcp::McpToolApprovalMode::Deny => "Deny",
        });
        let source_badge = preset.source.as_deref().map(|src| {
            if src.starts_with("codex_plugin:") {
                "Plugin"
            } else if src.starts_with("antigravity") {
                "Antigravity"
            } else if src.starts_with("workspace") {
                "Workspace"
            } else {
                "Codex"
            }
        });
        let endpoint_line = match preset.transport {
            cnx_runtime::mcp::McpTransport::StreamableHttp => format!("HTTP  {}", preset.url),
            cnx_runtime::mcp::McpTransport::Sse => format!("SSE   {}", preset.url),
            cnx_runtime::mcp::McpTransport::Stdio => {
                if preset.args.is_empty() {
                    preset.command.clone()
                } else {
                    format!("{} {}", preset.command, preset.args.join(" "))
                }
            }
        };

        let preset_id = preset.id.clone();
        let oauth_preset_id = preset.id.clone();
        let remove_id = preset.id.clone();
        let remove_invalid_id = preset.id.clone();
        let preset_for_mount = preset.clone();

        div()
            .v_flex()
            .w_full()
            .p(px(16.))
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
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(15.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(preset.name.clone()),
                            )
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .text_size(px(10.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(transport_short_tag(preset.transport)),
                            )
                            .when_some(source_badge, |row, tag| {
                                row.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.shortcut_bg))
                                        .text_size(px(10.5))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(tag),
                                )
                            })
                            .when_some(approval_badge, |row, tag| {
                                row.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.shortcut_bg))
                                        .text_size(px(10.5))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(tag),
                                )
                            })
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .bg(rgba(badge_bg))
                                    .text_size(self.ui_text(11.))
                                    .font_medium()
                                    .text_color(rgb(badge_fg))
                                    .child(badge_label),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .when(needs_oauth, |row| {
                                row.child(
                                    Button::new(SharedString::from(format!(
                                        "mcp-oauth-{}",
                                        preset.id
                                    )))
                                    .secondary()
                                    .small()
                                    .child(self.tr("OAuth 登录", "OAuth Login"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_mcp_oauth_login(&oauth_preset_id, cx);
                                    })),
                                )
                            })
                            .child(if is_connected {
                                Button::new(SharedString::from(format!(
                                    "mcp-disconnect-{}",
                                    preset.id
                                )))
                                .secondary()
                                .small()
                                .child(self.tr("断开连接", "Disconnect"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.disconnect_mcp_server(&preset_id, cx);
                                }))
                            } else {
                                Button::new(SharedString::from(format!("mcp-mount-{}", preset.id)))
                                    .primary()
                                    .small()
                                    .disabled(is_connecting || has_strict_issues)
                                    .child(self.tr("一键挂载", "Mount"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.mount_mcp_preset(preset_for_mount.clone(), cx);
                                    }))
                            })
                            .child({
                                let inspect_id = preset.id.clone();
                                let inspected = self.mcp_ui.mcp_inspector_server_id.as_deref()
                                    == Some(preset.id.as_str());
                                Button::new(SharedString::from(format!(
                                    "mcp-inspect-{}",
                                    preset.id
                                )))
                                .ghost()
                                .small()
                                .selected(inspected)
                                .child(self.tr("调试台", "Inspector"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_mcp_inspector(inspect_id.clone(), cx);
                                }))
                            })
                            .child({
                                let logs_id = preset.id.clone();
                                let logs_open = self.mcp_ui.mcp_logs_expanded.contains(&preset.id);
                                Button::new(SharedString::from(format!(
                                    "mcp-logs-toggle-{}",
                                    preset.id
                                )))
                                .ghost()
                                .small()
                                .selected(logs_open)
                                .child(self.tr("日志", "Logs"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_mcp_server_logs_action(&logs_id, cx);
                                }))
                            })
                            .child({
                                let restart_id = preset.id.clone();
                                Button::new(SharedString::from(format!(
                                    "mcp-restart-{}",
                                    preset.id
                                )))
                                .ghost()
                                .small()
                                .disabled(has_strict_issues)
                                .child(self.tr("重启", "Restart"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.restart_mcp_server(&restart_id, cx);
                                }))
                            })
                            .when(is_removable, |row| {
                                row.child(
                                    Button::new(SharedString::from(format!(
                                        "mcp-remove-{}",
                                        preset.id
                                    )))
                                    .ghost()
                                    .small()
                                    .icon(Glyph::Trash)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_saved_mcp_server(&remove_id, cx);
                                    })),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgba(c.card_user_bg))
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(11.5))
                    .text_color(rgba(c.foreground_subtle))
                    .min_w_0()
                    .truncate()
                    .child(endpoint_line),
            )
            .when(has_strict_issues, |col| {
                col.child(
                    div()
                        .p(px(12.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgb(c.workflow_error))
                        .bg(rgba(c.destructive_surface))
                        .v_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(self.ui_text(12.5))
                                        .font_semibold()
                                        .text_color(rgb(c.workflow_error))
                                        .child(crate::brand_icons::vector_micro_icon(
                                            crate::brand_icons::VectorMicroGlyph::Shield,
                                            13.,
                                            c.workflow_error,
                                        ))
                                        .child(self.tr(
                                            ".strict() 单服务容错隔离：检测到非法配置字段（其余 MCP 服务不受影响）",
                                            ".strict() Per-Server Fault Isolation: Invalid schema fields detected",
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "mcp-strict-edit-toml-{}",
                                                preset.id
                                            )))
                                            .secondary()
                                            .xsmall()
                                            .child(self.tr(
                                                "打开 .codex/config.toml 修复",
                                                "Edit .codex/config.toml",
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.settings_ui.extensions_tab = 2;
                                                this.load_project_codex_toml_into_editor(
                                                    window, cx,
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .when(is_removable, |actions| {
                                            actions.child(
                                                Button::new(SharedString::from(format!(
                                                    "mcp-strict-rm-{}",
                                                    preset.id
                                                )))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("移除无效项", "Remove Invalid"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.remove_saved_mcp_server(
                                                        &remove_invalid_id,
                                                        cx,
                                                    );
                                                })),
                                            )
                                        }),
                                ),
                        )
                        .children(config_issues.into_iter().map(|issue| {
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(rgb(c.card_bg))
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgba(c.destructive_surface))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .text_color(rgb(c.workflow_error))
                                        .child(issue.field),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(160.))
                                        .text_size(px(11.5))
                                        .text_color(rgb(c.text_primary))
                                        .child(issue.message),
                                )
                                .when_some(issue.suggestion, |row, sug| {
                                    row.child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(rgba(c.card_user_bg))
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(rgb(c.accent_green))
                                            .child(format!(
                                                "{}: {sug}",
                                                self.tr("建议字段", "Did you mean")
                                            )),
                                    )
                                })
                        })),
                )
            })
            .when_some(
                match &status {
                    McpServerStatus::Error(err) => Some(err.clone()),
                    _ => None,
                },
                |col, err_msg| {
                    let is_zh = self.language == Language::Chinese;
                    let display_err = dedupe_mcp_error_text(&err_msg);
                    let key_line = mcp_error_key_line(&err_msg);
                    let summary_advice = if is_zh {
                        if err_msg.contains("CSPRNG") || err_msg.contains("SystemRoot") {
                            "原因：Node.js 运行时缺少系统环境变量导致加密随机数初始化失败。建议：点击「重试连接」使用修复后的系统环境重新拉起服务。"
                        } else if err_msg.contains("not found")
                            || err_msg.contains("program not found")
                            || err_msg.contains("WinError 2")
                        {
                            "原因：未找到启动命令（如 npx / node / uvx）。建议：确认本机已安装 Node.js 或对应运行时并加入 PATH，随后点击「重试连接」。"
                        } else if err_msg.contains("closed stdout unexpectedly") {
                            "原因：扩展服务子进程在握手阶段提前退出。建议：检查命令参数、网络代理或依赖包完整性后点击「重试连接」，也可展开技术堆栈排查。"
                        } else {
                            "原因：扩展服务握手或通信失败。建议：检查本地运行环境与服务配置后点击「重试连接」，或复制错误详情排查。"
                        }
                    } else {
                        "MCP connection failed. Check runtime dependencies and configuration, then click Retry Connection or expand technical details below."
                    };
                    let stack_key = format!("mcp-err-stack:{}", preset.id);
                    let stack_open = self.mcp_ui.mcp_logs_expanded.contains(&stack_key);
                    let stack_toggle_id = stack_key.clone();
                    let retry_id = preset.id.clone();
                    let copy_err = display_err.clone();
                    col.child(
                        div()
                            .p(px(12.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(c.workflow_error))
                            .bg(rgba(c.destructive_surface))
                            .v_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.5))
                                            .font_semibold()
                                            .text_color(rgb(c.workflow_error))
                                            .child(self.tr(
                                                "连接失败（当前未处于重连中）",
                                                "Connection failed (not currently reconnecting)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "mcp-err-retry-{}",
                                                    preset.id
                                                )))
                                                .primary()
                                                .xsmall()
                                                .child(self.tr("重试连接", "Retry Connection"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.restart_mcp_server(&retry_id, cx);
                                                })),
                                            )
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "mcp-err-copy-{}",
                                                    preset.id
                                                )))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("复制错误详情", "Copy Error"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            copy_err.clone(),
                                                        ),
                                                    );
                                                    this.mcp_ui.mcp_notice = this
                                                        .tr(
                                                            "已复制错误详情到剪贴板。",
                                                            "Copied error details to clipboard.",
                                                        )
                                                        .to_string();
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "mcp-err-stack-toggle-{}",
                                                    preset.id
                                                )))
                                                .ghost()
                                                .xsmall()
                                                .child(if stack_open {
                                                    self.tr("收起技术堆栈 ▾", "Hide Stack Trace ▾")
                                                } else {
                                                    self.tr("展开技术堆栈 ▸", "Show Stack Trace ▸")
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if !this
                                                        .mcp_ui
                                                        .mcp_logs_expanded
                                                        .remove(&stack_toggle_id)
                                                    {
                                                        this.mcp_ui
                                                            .mcp_logs_expanded
                                                            .insert(stack_toggle_id.clone());
                                                    }
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgb(c.text_primary))
                                    .child(summary_advice),
                            )
                            .when_some(key_line, |card, key| {
                                card.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .px(px(8.))
                                        .py(px(4.5))
                                        .rounded(px(6.))
                                        .bg(rgb(c.root_bg))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(10.5))
                                        .text_color(rgb(c.text_primary))
                                        .child(key),
                                )
                            })
                            .when(stack_open, |card| {
                                card.child(
                                    div()
                                        .id("mcp-summary-advice-scroll")
                                        .p(px(8.))
                                        .max_h(px(180.))
                                        .overflow_y_scroll()
                                        .rounded(px(6.))
                                        .bg(rgb(c.root_bg))
                                        .text_size(px(11.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_color(rgb(c.workflow_error))
                                        .child(display_err),
                                )
                            }),
                    )
                },
            )
            .when(!connected_tools.is_empty(), |col| {
                let enabled_cnt = connected_tools
                    .iter()
                    .filter(|t| !preset.disabled_tools.iter().any(|d| d == &t.name))
                    .count();
                let total_cnt = connected_tools.len();
                col.child(
                    div()
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_semibold()
                                .text_color(rgba(c.foreground_subtle))
                                .child(if self.language == Language::Chinese {
                                    format!("可用工具开关 ({enabled_cnt}/{total_cnt} 已启用)")
                                } else {
                                    format!("Tool Toggles ({enabled_cnt}/{total_cnt} enabled)")
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(5.))
                                .children(connected_tools.into_iter().map(|t| {
                                    let enabled =
                                        !preset.disabled_tools.iter().any(|d| d == &t.name);
                                    let sid = preset.id.clone();
                                    let tname = t.name.clone();
                                    Button::new(format!("mcp-tool-{}-{}", preset.id, t.name))
                                        .ghost()
                                        .small()
                                        .h(px(24.))
                                        .px(px(8.))
                                        .selected(enabled)
                                        .tooltip(t.description)
                                        .child(t.name)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_mcp_disabled_tool(&sid, &tname, cx);
                                        }))
                                })),
                        ),
                )
            })
            .when(!connected_resources.is_empty(), |col| {
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_semibold()
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr("资源 (@mcp):", "Resources (@mcp):")),
                        )
                        .children(connected_resources.into_iter().flat_map(|r| {
                            let sid = preset.id.clone();
                            let preview_sid = sid.clone();
                            let preview_uri = r.uri.clone();
                            let token = format!("@mcp:{}:{} ", sid, r.uri);
                            let label = if r.name.is_empty() {
                                r.uri.clone()
                            } else {
                                r.name.clone()
                            };
                            [
                                Button::new(format!("mcp-res-{}-{}", sid, r.uri))
                                    .outline()
                                    .xsmall()
                                    .h(px(22.))
                                    .px(px(6.))
                                    .tooltip(token.clone())
                                    .child(format!("@{label}"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let cur = this.input_state.read(cx).value().to_string();
                                        let next = if cur.trim().is_empty() {
                                            token.clone()
                                        } else {
                                            format!("{} {}", cur.trim_end(), token)
                                        };
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(next.clone(), window, cx);
                                        });
                                        this.draft_state.drafts.insert(this.session.id.clone(), next);
                                        this.focus_composer(window, cx);
                                    }))
                                    .into_any_element(),
                                Button::new(format!(
                                    "mcp-res-prev-{}-{}",
                                    preview_sid, preview_uri
                                ))
                                .ghost()
                                .xsmall()
                                .h(px(22.))
                                .px(px(4.))
                                .tooltip(self.tr("预览资源内容", "Preview resource"))
                                .child(self.tr("预览", "View"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.preview_mcp_resource_action(
                                        preview_sid.clone(),
                                        preview_uri.clone(),
                                        cx,
                                    );
                                }))
                                .into_any_element(),
                            ]
                        })),
                )
            })
            .when(!connected_prompts.is_empty(), |col| {
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_semibold()
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr("提示词 (/mcp):", "Prompts (/mcp):")),
                        )
                        .children(connected_prompts.into_iter().map(|p| {
                            let sid = preset.id.clone();
                            let token = format!("/mcp:{}:{} ", sid, p.name);
                            Button::new(format!("mcp-prompt-{}-{}", sid, p.name))
                                .outline()
                                .xsmall()
                                .h(px(22.))
                                .px(px(6.))
                                .tooltip(p.description.clone())
                                .child(format!("/{}", p.name))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.input_state.update(cx, |input, cx| {
                                        input.set_value(token.clone(), window, cx);
                                    });
                                    this.draft_state
                                        .drafts
                                        .insert(this.session.id.clone(), token.clone());
                                    this.focus_composer(window, cx);
                                }))
                        })),
                )
            })
            .when(self.mcp_ui.mcp_logs_expanded.contains(&preset.id), |col| {
                let sid = preset.id.clone();
                let sid_refresh = sid.clone();
                let log_text = self
                    .mcp_ui
                    .mcp_logs_snapshot
                    .get(&sid)
                    .cloned()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| self.mcp_manager.stderr_logs(&sid));
                let log_copy = log_text.clone();
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.root_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .child(self.tr(
                                            "MCP Stderr 实时日志",
                                            "MCP Live Stderr Logs",
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!("mcp-logs-refresh-{sid}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("刷新", "Refresh"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.refresh_mcp_server_logs_action(
                                                        &sid_refresh,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("mcp-logs-copy-{sid}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("复制", "Copy"))
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            log_copy.clone(),
                                                        ),
                                                    );
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(c.card_user_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(10.5))
                                .text_color(rgba(c.foreground_subtle))
                                .child(if log_text.trim().is_empty() {
                                    self.tr("暂无 stderr 输出。", "No stderr output yet.")
                                        .to_string()
                                } else {
                                    log_text
                                }),
                        ),
                )
            })
            .when(
                self.mcp_ui.mcp_inspector_server_id.as_deref() == Some(preset.id.as_str()),
                |col| {
                    let logs = self.mcp_manager.stderr_logs(&preset.id);
                    let run_id = preset.id.clone();
                    let bind_id = preset.id.clone();
                    col.child(
                        div()
                            .p_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.root_bg))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .child(self.tr(
                                        "MCP 调试台 / 工具试跑 / 密钥绑定",
                                        "MCP Inspector / Tool Runner / Secret Bindings",
                                    )),
                            )
                            .when(!logs.trim().is_empty(), |box_div| {
                                box_div.child(
                                    div()
                                        .p_2()
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(10.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .child(logs),
                                )
                            })
                            .when_some(self.mcp_ui.inputs.as_ref(), |box_div, mcp_inputs| {
                                box_div
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div().flex_1().child(
                                                    self.settings_field(&mcp_inputs.mcp_inspector_tool_input, c),
                                                ),
                                            )
                                            .child(
                                                Button::new(format!(
                                                    "mcp-run-tool-{}",
                                                    preset.id
                                                ))
                                                .primary()
                                                .small()
                                                .h(px(32.)).px(px(12.)).rounded(px(8.)).child(self.tr("执行工具", "Call Tool"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.run_mcp_inspector_tool(
                                                        run_id.clone(),
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                                    .child(
                                        div().h(px(68.)).child(
                                            gpui_kit::component::input::Textarea::new(
                                                &mcp_inputs.mcp_inspector_args_input,
                                            )
                                            .h_full(),
                                        ),
                                    )
                            })
                            .when(!self.mcp_ui.mcp_inspector_output.is_empty(), |box_div| {
                                box_div.child(
                                    div()
                                        .p_2()
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .child(self.mcp_ui.mcp_inspector_output.clone()),
                                )
                            })
                            .when_some(
                                self.mcp_ui
                                    .mcp_resource_preview
                                    .as_ref()
                                    .filter(|(sid, _, _)| sid == &preset.id)
                                    .cloned(),
                                |box_div, (_, ruri, rcontent)| {
                                    box_div.child(
                                        div()
                                            .p_2()
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .bg(rgba(c.card_user_bg))
                                            .v_flex()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .font_semibold()
                                                    .text_color(rgb(c.link))
                                                    .child(format!("Resource: {ruri}")),
                                            )
                                            .child(
                                                div()
                                                    .id("mcp-resource-preview-scroll")
                                                    .max_h(px(140.))
                                                    .overflow_y_scroll()
                                                    .text_size(px(11.))
                                                    .font_family(cx.theme().mono_font_family.clone())
                                                    .child(rcontent),
                                            ),
                                    )
                                },
                            )
                            .when_some(self.mcp_ui.inputs.as_ref(), |box_div, mcp_inputs| {
                                box_div.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div().flex_1().child(
                                                self.settings_field(&mcp_inputs.mcp_secret_env_key_input, c),
                                            ),
                                        )
                                        .child(
                                            div().flex_1().child(
                                                self.settings_field(&mcp_inputs.mcp_secret_name_input, c),
                                            ),
                                        )
                                        .child(
                                            Button::new(format!("mcp-bind-sec-{}", preset.id))
                                                .outline()
                                                .small()
                                                .h(px(32.)).px(px(12.)).rounded(px(8.)).child(self.tr("绑定密钥", "Bind Secret"))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.bind_mcp_secret_env(
                                                            &bind_id, window, cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                )
                            })
                            .when(!preset.secret_env_bindings.is_empty(), |box_div| {
                                let unbind_sid = preset.id.clone();
                                box_div.child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .children(preset.secret_env_bindings.iter().map(
                                            |(env_k, sec_v)| {
                                                let s = unbind_sid.clone();
                                                let k = env_k.clone();
                                                Button::new(format!("mcp-sec-chip-{s}-{env_k}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(format!("{env_k}←{sec_v} ×"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.unbind_mcp_secret_env(&s, &k, cx);
                                                    }))
                                            },
                                        )),
                                )
                            }),
                    )
                },
            )
            .into_any_element()
    }

    fn render_mcp_catalog_and_custom_pane(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let active_cat = self.sync_remote.mcp_catalog_category.clone();
        let catalog = cnx_runtime::mcp::builtin_catalog();
        let categories = [
            "All",
            "Desktop & OS",
            "Browser",
            "Git & Issues",
            "Database",
            "Docs & Search",
            "DevOps & Design",
        ];
        let existing_ids: HashSet<&str> = self
            .preferences
            .mcp_servers
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        let filtered: Vec<_> = catalog
            .into_iter()
            .filter(|e| active_cat == "All" || e.category == active_cat)
            .collect();
        let mcp_untranslated_count = self
            .skill_i18n_cache
            .collect_mcp_targets(&self.sync_remote.mcp_registry_results)
            .len();

        div()
            .v_flex()
            .w_full()
            .p(px(16.))
            .gap(px(12.))
            .child(
                div()
                    .v_flex()
                    .p(px(12.))
                    .gap(px(8.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgba(c.settings_border))
                    .bg(rgba(c.card_user_bg))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .child(self.tr(
                                        "自定义新增 MCP 服务",
                                        "Add Custom MCP Server",
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("mcp-tr-http")
                                            .ghost()
                                            .xsmall()
                                            .selected(
                                                self.mcp_ui.mcp_transport
                                                    == cnx_runtime::mcp::McpTransport::StreamableHttp,
                                            )
                                            .child("Streamable HTTP")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.mcp_ui.mcp_transport =
                                                    cnx_runtime::mcp::McpTransport::StreamableHttp;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-tr-sse")
                                            .ghost()
                                            .xsmall()
                                            .selected(
                                                self.mcp_ui.mcp_transport
                                                    == cnx_runtime::mcp::McpTransport::Sse,
                                            )
                                            .child("Legacy SSE")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.mcp_ui.mcp_transport =
                                                    cnx_runtime::mcp::McpTransport::Sse;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-tr-stdio")
                                            .ghost()
                                            .xsmall()
                                            .selected(
                                                self.mcp_ui.mcp_transport
                                                    == cnx_runtime::mcp::McpTransport::Stdio,
                                            )
                                            .child("Local Stdio")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.mcp_ui.mcp_transport =
                                                    cnx_runtime::mcp::McpTransport::Stdio;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when_some(self.mcp_ui.inputs.as_ref(), |col, mcp_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .w(px(140.))
                                        .child(self.settings_field(&mcp_inputs.mcp_name_input, c)),
                                )
                                .child(
                                    div().flex_1().child(self.settings_field(&mcp_inputs.mcp_command_or_url_input, c)),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(self.settings_field(&mcp_inputs.mcp_args_input, c)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(self.settings_field(&mcp_inputs.mcp_header_input, c)),
                                )
                                .child(
                                    Button::new("mcp-save-custom")
                                        .primary()
                                        .small()
                                        .h(px(32.)).px(px(12.)).rounded(px(8.)).child(self.tr("连接并保存", "Connect & Save"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_custom_mcp_server_from_form(window, cx);
                                        })),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child(self.tr(
                                "精选 MCP 模板市场 & GitHub 社区目录",
                                "Curated MCP Catalog & GitHub Community Registry",
                            )),
                    )
                    .when(
                        mcp_untranslated_count > 0 || self.skill_prompt.skill_translate_busy,
                        |row| {
                            let lbl = if self.skill_prompt.skill_translate_busy {
                                self.t().skills_translating_btn.to_string()
                            } else if is_zh {
                                format!("翻译搜索结果 ({mcp_untranslated_count})")
                            } else {
                                format!("Translate Results ({mcp_untranslated_count})")
                            };
                            row.child(
                                Button::new("mcp-translate-results-btn")
                                    .secondary()
                                    .xsmall()
                                    .disabled(self.skill_prompt.skill_translate_busy)
                                    .child(lbl)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.translate_mcp_registry_results(cx);
                                    })),
                            )
                        },
                    ),
            )
            .child(div().h_flex().flex_wrap().gap(px(4.)).children(
                categories.into_iter().map(|cat| {
                    let selected = active_cat == cat;
                    let cat_label = cnx_runtime::mcp::localized_mcp_category_label(cat, is_zh);
                    Button::new(format!("mcp-cat-{cat}"))
                        .ghost()
                        .xsmall()
                        .selected(selected)
                        .child(cat_label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sync_remote.mcp_catalog_category = cat.to_string();
                            cx.notify();
                        }))
                }),
            ))
            .child(div().h_flex().flex_wrap().gap(px(8.)).children(
                filtered.into_iter().map(|entry| {
                    let installed = existing_ids.contains(entry.config.id.as_str());
                    let eid = entry.config.id.clone();
                    let select_id = entry.config.id.clone();
                    let ename = entry.localized_name(is_zh).to_string();
                    let edesc = entry.localized_description(is_zh).to_string();
                    let ecat = entry.localized_category(is_zh).to_string();
                    let env_hint_line = (!entry.env_hints.is_empty()).then(|| {
                        format!(
                            "{}: {}",
                            self.tr("环境变量", "Env"),
                            entry.env_hints.join(", ")
                        )
                    });
                    let entry_clone = entry.clone();
                    div()
                        .w(px(252.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgba(c.card_user_bg))
                        .v_flex()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(self.ui_text(12.))
                                                .font_semibold()
                                                .child(ename),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(rgba(c.shortcut_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(ecat),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(gpui::relative(1.45))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(edesc),
                                )
                                .when_some(env_hint_line, |col, hint| {
                                    col.child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtlest))
                                            .truncate()
                                            .child(hint),
                                    )
                                }),
                        )
                        .child(
                            div().h_flex().justify_end().child(
                                Button::new(format!("mcp-cat-add-{eid}"))
                                    .secondary()
                                    .xsmall()
                                    .selected(installed)
                                    .child(if installed {
                                        self.tr("✓ 查看详情", "✓ View")
                                    } else {
                                        self.tr("+ 添加", "+ Add")
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !installed {
                                            this.install_mcp_catalog_entry(
                                                entry_clone.clone(),
                                                cx,
                                            );
                                        }
                                        this.mcp_ui.selected_mcp_nav = select_id.clone();
                                        cx.notify();
                                    })),
                            ),
                        )
                }),
            ))
            .child(
                div()
                    .h_flex()
                    .gap(px(6.))
                    .items_center()
                    .when_some(self.sync_remote.inputs.as_ref(), |row, sr_inputs| {
                        row.child(
                            div()
                                .flex_1()
                                .child(self.settings_field(&sr_inputs.mcp_registry_search_input, c)),
                        )
                    })
                    .child(
                        Button::new("mcp-gh-search-btn")
                            .primary()
                            .small()
                            .disabled(self.sync_remote.mcp_registry_loading)
                            .h(px(32.)).px(px(12.)).rounded(px(8.)).child(if self.sync_remote.mcp_registry_loading {
                                self.tr("搜索中…", "Searching…")
                            } else {
                                self.tr("搜 GitHub MCP", "Search GitHub")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_github_mcp_registry(cx);
                            })),
                    ),
            )
            .when(!self.sync_remote.mcp_registry_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.sync_remote.mcp_registry_notice.clone()),
                )
            })
            .when(!self.sync_remote.mcp_registry_results.is_empty(), |col| {
                col.children(
                    self.sync_remote
                        .mcp_registry_results
                        .iter()
                        .take(8)
                        .map(|entry| {
                            let id = entry.config.id.clone();
                            let select_id = entry.config.id.clone();
                            let cache_key = format!("mcp:{}", entry.config.id);
                            let (loc_name, loc_desc) = self.skill_i18n_cache.lookup_or_fallback(
                                &cache_key,
                                &entry.config.name,
                                &entry.description,
                                is_zh,
                            );
                            let loc_name = loc_name.to_string();
                            let loc_desc = loc_desc.to_string();
                            let entry_add = entry.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .p(px(6.))
                                .rounded(px(6.))
                                .bg(rgba(c.card_user_bg))
                                .child(
                                    div()
                                        .v_flex()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_medium()
                                                .child(loc_name),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .truncate()
                                                .child(loc_desc),
                                        ),
                                )
                                .child(
                                    Button::new(format!("mcp-gh-add-{id}"))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("安装", "Install"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.install_mcp_catalog_entry(entry_add.clone(), cx);
                                            this.mcp_ui.selected_mcp_nav = select_id.clone();
                                            cx.notify();
                                        })),
                                )
                        }),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{dedupe_mcp_error_text, mcp_error_key_line};

    #[test]
    fn dedupes_repeated_stderr_and_preserves_assertion_line() {
        let raw = "Failed to start MCP: child exited | stderr: cmd.exe[26704] Assertion failed: ncrypto::CSPRNG(nullptr, 0)\nclass std::shared_ptr<X> __cdecl node::Run(0x00007FF721C24287)\n | stderr: cmd.exe[29108] Assertion failed: ncrypto::CSPRNG(nullptr, 0)\nclass std::shared_ptr<X> __cdecl node::Run(0x00007FF721C24299)";
        let deduped = dedupe_mcp_error_text(raw);
        assert_eq!(deduped.matches("Assertion failed").count(), 1);
        assert!(deduped.contains("重复出现 2 次"));
        assert!(mcp_error_key_line(raw)
            .unwrap_or_default()
            .contains("Assertion failed"));
    }
}
