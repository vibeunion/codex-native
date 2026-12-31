use super::*;
use cnx_runtime::tools::desktop::{abort_hotkey_label, PermissionItem};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::{Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;

fn permission_badge_label(state: PermissionState, language: Language) -> &'static str {
    match (state, language) {
        (PermissionState::Granted, Language::Chinese) => "已授权",
        (PermissionState::Granted, _) => "Granted",
        (PermissionState::Denied, Language::Chinese) => "未授权",
        (PermissionState::Denied, _) => "Denied",
        (PermissionState::Unknown, Language::Chinese) => "待检测",
        (PermissionState::Unknown, _) => "Unknown",
        (PermissionState::Info, Language::Chinese) => "提示",
        (PermissionState::Info, _) => "Info",
    }
}

fn permission_badge_colors(state: PermissionState, c: &ThemeColors) -> (u32, u32) {
    match state {
        PermissionState::Granted => (c.card_user_bg, c.accent_green),
        PermissionState::Denied => (c.destructive_surface, c.workflow_error),
        PermissionState::Unknown | PermissionState::Info => (c.shortcut_bg, c.shortcut_foreground),
    }
}

impl PiDesktopApp {
    pub(crate) fn permissions_settings_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> Div {
        let report = &self.aux_ui.permissions_report;
        let is_zh = self.language == Language::Chinese;
        let title = if cfg!(target_os = "macos") {
            self.tr(
                "macOS 系统权限与自动化控制",
                "macOS Permissions & Automation",
            )
        } else if cfg!(target_os = "windows") {
            self.tr(
                "Windows 权限与桌面自动化",
                "Windows Permissions & Desktop Automation",
            )
        } else {
            self.tr("系统权限与自动化", "System Permissions & Automation")
        };

        let control_enabled = self.preferences.desktop_control_enabled;
        let (ctrl_bg, ctrl_fg) = if control_enabled {
            (c.card_user_bg, c.accent_green)
        } else {
            (c.shortcut_bg, c.shortcut_foreground)
        };

        let mut container = div()
            .v_flex()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.card_bg))
            .overflow_hidden()
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(12.))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(Icon::new(Glyph::Bot).size(px(15.)).flex_shrink_0())
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .child(title),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!(
                                        "{}: {} ({})",
                                        self.tr("全局紧急停止热键", "Global emergency abort hotkey"),
                                        abort_hotkey_label(),
                                        if self.native_ui._global_abort_hotkey.registered {
                                            self.tr("事件监听已激活", "Event hook active")
                                        } else {
                                            self.tr("窗口内快捷键可用", "In-window shortcut active")
                                        }
                                    )),
                            ),
                    )
                    .child(
                        Button::new("refresh-permissions")
                            .ghost()
                            .small()
                            .h(px(28.))
                            .px(px(10.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(self.ui_text(13.))
                                    .child(Icon::new(Glyph::RefreshCw).size(px(13.)).flex_shrink_0())
                                    .child(self.tr("重新检测", "Refresh")),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_permissions_report(cx);
                            })),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(12.))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .child(self.tr(
                                                "允许桌面控制（键鼠与应用操作）",
                                                "Allow desktop control (input & app actions)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgba(ctrl_bg))
                                            .text_size(self.ui_text(11.))
                                            .font_medium()
                                            .text_color(rgb(ctrl_fg))
                                            .child(if control_enabled {
                                                self.tr("已开启", "Enabled")
                                            } else {
                                                self.tr("仅只读", "Read-only")
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "默认开箱启用（已拦截系统提权弹窗与自身递归点击）；Balanced/YOLO 直接放行，Strict 按应用记住授权。",
                                        "Enabled by default (blocks OS auth prompts & self-recursion); Balanced/YOLO run friction-free, Strict remembers per-app trust.",
                                    )),
                            ),
                    )
                    .child(
                        Button::new("toggle-desktop-control")
                            .ghost()
                            .small()
                            .h(px(28.))
                            .px(px(10.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .font_medium()
                                    .child(if control_enabled {
                                        self.tr("关闭控制", "Disable")
                                    } else {
                                        self.tr("开启控制", "Enable")
                                    }),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_desktop_control(cx);
                            })),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child({
                let full_cdp = self.preferences.browser_full_cdp_enabled;
                let (cdp_bg, cdp_fg) = if full_cdp {
                    (c.card_user_bg, c.accent_green)
                } else {
                    (c.shortcut_bg, c.shortcut_foreground)
                };
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(12.))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .child(self.tr(
                                                "浏览器全量 CDP 诊断（Console / Network / Perf）",
                                                "Full Browser CDP Access (Console / Network / Perf)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgba(cdp_bg))
                                            .text_size(self.ui_text(11.))
                                            .font_medium()
                                            .text_color(rgb(cdp_fg))
                                            .child(if full_cdp {
                                                self.tr("已开启", "Enabled")
                                            } else {
                                                self.tr("已限制", "Restricted")
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "默认开启，允许 @Browser / @Chrome 直接读取控制台日志、网络耗时与页面性能指标。",
                                        "Enabled by default so @Browser and @Chrome can inspect console logs, failed requests, and performance metrics.",
                                    )),
                            ),
                    )
                    .child(
                        Button::new("toggle-browser-full-cdp")
                            .ghost()
                            .small()
                            .h(px(28.))
                            .px(px(10.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .font_medium()
                                    .child(if full_cdp {
                                        self.tr("关闭", "Disable")
                                    } else {
                                        self.tr("开启", "Enable")
                                    }),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preferences.browser_full_cdp_enabled =
                                    !this.preferences.browser_full_cdp_enabled;
                                this.persist_active_session();
                                cx.notify();
                            })),
                    )
            });

        for item in &report.items {
            container = container
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(self.permission_row(item, is_zh, c, cx));
        }

        if !self.aux_ui.permissions_notice.is_empty() {
            container = container
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(
                    div()
                        .px(px(16.))
                        .py(px(10.))
                        .text_size(self.ui_text(12.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.aux_ui.permissions_notice.clone()),
                );
        }

        container
    }

    fn permission_row(
        &self,
        item: &PermissionItem,
        is_zh: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = if is_zh {
            item.name_zh.clone()
        } else {
            item.name_en.clone()
        };
        let detail = if is_zh {
            item.detail_zh.clone()
        } else {
            item.detail_en.clone()
        };
        let (badge_bg, badge_fg) = permission_badge_colors(item.state, c);
        let badge_text = permission_badge_label(item.state, self.language);
        let perm_id_req = item.id.clone();
        let perm_id_open = item.id.clone();

        div()
            .h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().text_size(self.ui_text(14.)).font_medium().child(name))
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .bg(rgba(badge_bg))
                                    .text_size(self.ui_text(11.))
                                    .font_medium()
                                    .text_color(rgb(badge_fg))
                                    .child(badge_text),
                            ),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .flex_shrink_0()
                    .when(item.can_request, |row| {
                        row.child(
                            Button::new(SharedString::from(format!("req-perm-{}", item.id)))
                                .ghost()
                                .small()
                                .h(px(28.))
                                .px(px(8.))
                                .child(
                                    div()
                                        .text_size(self.ui_text(12.))
                                        .child(self.tr("请求授权", "Request")),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.trigger_request_permission(perm_id_req.clone(), cx);
                                })),
                        )
                    })
                    .when(item.can_open_settings, |row| {
                        row.child(
                            Button::new(SharedString::from(format!("open-perm-{}", item.id)))
                                .ghost()
                                .small()
                                .h(px(28.))
                                .px(px(8.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(self.ui_text(12.))
                                        .child(
                                            Icon::new(Glyph::ExternalLink)
                                                .size(px(12.))
                                                .flex_shrink_0(),
                                        )
                                        .child(self.tr("系统设置", "Settings")),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.trigger_open_permission_settings(perm_id_open.clone(), cx);
                                })),
                        )
                    }),
            )
    }

    pub(crate) fn automation_stop_bar(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(active) = &self.native_ui.active_automation_tool else {
            return div().into_any_element();
        };
        let tool_label = if active.tool_name == "browser" {
            self.tr("浏览器自动化运行中", "Browser automation active")
        } else {
            self.tr("桌面自动化运行中", "Desktop automation active")
        };
        let stop_variant = ButtonCustomVariant::new(cx)
            .color(rgb(c.workflow_error).into())
            .foreground(rgb(0xffffff).into())
            .hover(rgb(c.workflow_error).alpha(0.85).into())
            .active(rgb(c.workflow_error).alpha(0.75).into());

        div()
            .id("automation-floating-stop-bar")
            .absolute()
            .bottom(px(20.))
            .left_0()
            .right_0()
            .h_flex()
            .justify_center()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(999.))
                    .border_1()
                    .border_color(rgba(c.destructive_border))
                    .bg(rgb(c.panel_bg))
                    .shadow_lg()
                    .child(
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .rounded_full()
                            .bg(rgb(c.workflow_error)),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(if active.target_detail.trim().is_empty() {
                                format!(
                                    "{tool_label} · {} ({}s)",
                                    active.action,
                                    active.started_at.elapsed().as_secs()
                                )
                            } else {
                                format!(
                                    "{tool_label} · {} · {} ({}s)",
                                    active.action,
                                    active.target_detail.trim(),
                                    active.started_at.elapsed().as_secs()
                                )
                            }),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(6.))
                            .bg(rgb(c.shortcut_bg))
                            .text_color(rgb(c.shortcut_foreground))
                            .text_size(self.ui_text(11.))
                            .font_medium()
                            .child(abort_hotkey_label()),
                    )
                    .child(
                        Button::new("floating-emergency-stop")
                            .custom(stop_variant)
                            .small()
                            .h(px(26.))
                            .px(px(10.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(self.ui_text(12.))
                                    .font_medium()
                                    .child(Icon::new(Glyph::Square).size(px(11.)).flex_shrink_0())
                                    .child(self.tr("立即停止", "Stop Now")),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stop_run(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn computer_use_permission_wizard_banner(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.native_ui.dismissed_cu_perm_wizard || !self.preferences.desktop_control_enabled {
            return None;
        }
        let draft = self.input_state.read(cx).value();
        let session_uses_cu = crate::workbench::mentions::prompt_requests_computer_use(&draft)
            || self.session.messages.iter().rev().take(12).any(|m| {
                crate::workbench::mentions::prompt_requests_computer_use(&m.content)
                    || m.tool_calls.iter().flatten().any(|tc| {
                        tc.name == "desktop"
                            || cnx_runtime::cua_env::is_cua_driver_mcp_tool_name(&tc.name)
                    })
                    || m.tool_result.as_ref().is_some_and(|tr| {
                        tr.name == "desktop"
                            || cnx_runtime::cua_env::is_cua_driver_mcp_tool_name(&tr.name)
                    })
            });
        if !session_uses_cu {
            return None;
        }
        let denied: Vec<&PermissionItem> = self
            .aux_ui
            .permissions_report
            .items
            .iter()
            .filter(|item| item.state == PermissionState::Denied)
            .collect();
        if denied.is_empty() {
            return None;
        }
        let is_zh = self.language == Language::Chinese;
        Some(
            div()
                .id("cu-permission-wizard-banner")
                .mb_2()
                .p_3()
                .rounded(px(10.))
                .border_1()
                .border_color(rgba(c.destructive_border))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(self.ui_text(12.5))
                                .font_semibold()
                                .text_color(rgb(c.text_primary))
                                .child(if is_zh {
                                    "Computer Use 权限引导：桌面操控需要以下系统权限"
                                } else {
                                    "Computer Use Setup: Desktop control needs OS permissions"
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("cu-perm-recheck")
                                        .ghost()
                                        .xsmall()
                                        .child(if is_zh { "重新检测" } else { "Recheck" })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_permissions_report(cx);
                                        })),
                                )
                                .child(
                                    Button::new("cu-perm-dismiss")
                                        .ghost()
                                        .xsmall()
                                        .child(if is_zh { "暂不提示" } else { "Dismiss" })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.native_ui.dismissed_cu_perm_wizard = true;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .children(denied.into_iter().enumerate().map(|(idx, item)| {
                    let id_req = item.id.clone();
                    let id_open = item.id.clone();
                    let label = if is_zh {
                        item.name_zh.clone()
                    } else {
                        item.name_en.clone()
                    };
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(8.))
                        .bg(rgba(c.card_user_bg))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(self.ui_text(12.))
                                .text_color(rgb(c.text_primary))
                                .child(format!(
                                    "{} · {}",
                                    label,
                                    permission_badge_label(item.state, self.language)
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .when(item.can_request, |row| {
                                    row.child(
                                        Button::new(("cu-wiz-req", idx))
                                            .primary()
                                            .xsmall()
                                            .child(if is_zh { "一键授权" } else { "Grant" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.trigger_request_permission(id_req.clone(), cx);
                                            })),
                                    )
                                })
                                .when(item.can_open_settings, |row| {
                                    row.child(
                                        Button::new(("cu-wiz-open", idx))
                                            .secondary()
                                            .xsmall()
                                            .child(if is_zh {
                                                "打开系统设置"
                                            } else {
                                                "System Settings"
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.trigger_open_permission_settings(
                                                    id_open.clone(),
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        )
                }))
                .into_any_element(),
        )
    }
}

pub(super) fn extract_automation_action_impl(
    tool_name: &str,
    arguments: &serde_json::Value,
) -> Option<String> {
    if matches!(tool_name, "browser" | "desktop") {
        let action = arguments
            .get("action")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("run");
        return Some(action.to_string());
    }
    if let Some(remote) = cnx_runtime::cua_env::extract_cua_driver_remote_tool(tool_name) {
        if matches!(
            remote.to_ascii_lowercase().as_str(),
            "apps" | "computer" | "browser"
        ) {
            if let Some(sub) = arguments
                .get("action")
                .or_else(|| arguments.get("op"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(sub.to_string());
            }
        }
        return Some(remote.to_string());
    }
    None
}

pub fn extract_automation_target_detail(tool_name: &str, arguments: &serde_json::Value) -> String {
    if !matches!(tool_name, "browser" | "desktop")
        && !cnx_runtime::cua_env::is_cua_driver_mcp_tool_name(tool_name)
    {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    let mut has_target = false;
    for key in ["app", "app_name", "window_title", "bundle_id", "url"] {
        if let Some(val) = arguments
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let short: String = val.chars().take(24).collect();
            parts.push(short);
            has_target = true;
            break;
        }
    }
    if !has_target {
        if let Some(pid) = arguments
            .get("pid")
            .and_then(|v| v.as_u64())
            .filter(|&p| p > 0)
        {
            parts.push(format!("pid:{pid}"));
        }
    }
    if let (Some(x), Some(y)) = (
        arguments.get("x").and_then(|v| v.as_f64()),
        arguments.get("y").and_then(|v| v.as_f64()),
    ) {
        parts.push(format!("({:.0},{:.0})", x, y));
    } else {
        for key in ["element_token", "selector", "node_id", "key", "keys"] {
            if let Some(val) = arguments
                .get(key)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let short: String = val.chars().take(20).collect();
                parts.push(short);
                break;
            }
        }
    }
    parts.join(" · ")
}
