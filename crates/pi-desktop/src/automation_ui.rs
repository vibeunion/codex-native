use super::*;
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::{Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use pi_agent_core::mcp::{builtin_presets, McpServerConfig, McpServerStatus};
use pi_agent_core::tools::desktop::{
    abort_hotkey_label, check_permissions, open_permission_settings, request_permission,
    PermissionItem, PermissionState,
};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct ActiveAutomationTool {
    pub tool_name: String,
    pub action: String,
    pub started_at: Instant,
}

pub struct GlobalAbortHotkey {
    _manager: Option<GlobalHotKeyManager>,
    pub registered: bool,
}

impl GlobalAbortHotkey {
    pub fn register() -> (Self, tokio::sync::mpsc::UnboundedReceiver<()>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let manager = match GlobalHotKeyManager::new() {
            Ok(manager) => manager,
            Err(_) => {
                return (
                    Self {
                        _manager: None,
                        registered: false,
                    },
                    rx,
                );
            }
        };

        let modifiers = if cfg!(target_os = "macos") {
            Some(Modifiers::META | Modifiers::SHIFT)
        } else {
            Some(Modifiers::CONTROL | Modifiers::ALT)
        };
        let hotkey = HotKey::new(modifiers, Code::Escape);
        let hotkey_id = hotkey.id();
        if manager.register(hotkey).is_err() {
            return (
                Self {
                    _manager: Some(manager),
                    registered: false,
                },
                rx,
            );
        }

        let _ = std::thread::Builder::new()
            .name("global-abort-hotkey".into())
            .spawn(move || {
                let receiver = GlobalHotKeyEvent::receiver();
                while let Ok(event) = receiver.recv() {
                    if event.id == hotkey_id
                        && event.state == HotKeyState::Pressed
                        && tx.send(()).is_err()
                    {
                        break;
                    }
                }
            });

        (
            Self {
                _manager: Some(manager),
                registered: true,
            },
            rx,
        )
    }
}

pub fn extract_automation_action(tool_name: &str, arguments: &serde_json::Value) -> Option<String> {
    if !matches!(tool_name, "browser" | "desktop") {
        return None;
    }
    let action = arguments
        .get("action")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("run");
    Some(action.to_string())
}

pub fn should_show_floating_stop_bar(
    is_executing: bool,
    active_tool: Option<&ActiveAutomationTool>,
) -> bool {
    is_executing && active_tool.is_some()
}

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
    pub fn toggle_desktop_control(&mut self, cx: &mut Context<Self>) {
        self.preferences.desktop_control_enabled = !self.preferences.desktop_control_enabled;
        self.permissions_notice = if self.preferences.desktop_control_enabled {
            self.tr(
                "已开启桌面写操作（点击/输入/热键/启动应用）；执行前仍需通过工具审批。",
                "Desktop control writes enabled (click/type/hotkey/launch); approval still applies.",
            )
            .to_string()
        } else {
            self.tr(
                "已关闭桌面写操作：Agent 仅可读取窗口、控件树与截屏，无法注入键鼠。",
                "Desktop control writes disabled: only read-only windows/UI tree/screenshots allowed.",
            )
            .to_string()
        };
        self.persist_active_session();
        cx.notify();
    }

    pub fn refresh_permissions_report(&mut self, cx: &mut Context<Self>) {
        self.permissions_report = check_permissions();
        self.permissions_notice = self
            .tr(
                "已刷新系统权限与自动化状态。",
                "Refreshed system permissions and automation status.",
            )
            .to_string();
        cx.notify();
    }

    pub fn trigger_request_permission(&mut self, permission_id: String, cx: &mut Context<Self>) {
        match request_permission(&permission_id) {
            Ok(report) => {
                self.permissions_report = report;
                self.permissions_notice = self
                    .tr(
                        "已发起系统授权请求；若系统弹出权限框，请在授权后稍候或点击「重新检测」。",
                        "Requested system permission. After granting in the OS prompt, status will refresh automatically.",
                    )
                    .to_string();
                self.schedule_permissions_poll(cx);
            }
            Err(err) => {
                self.permissions_notice = format!(
                    "{}: {err}",
                    self.tr("请求授权失败", "Permission request failed")
                );
            }
        }
        cx.notify();
    }

    pub fn trigger_open_permission_settings(
        &mut self,
        permission_id: String,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = open_permission_settings(&permission_id) {
            self.permissions_notice = format!(
                "{}: {err}",
                self.tr("打开系统设置失败", "Could not open system settings")
            );
            cx.notify();
        } else {
            self.schedule_permissions_poll(cx);
        }
    }

    pub(crate) fn schedule_permissions_poll(&mut self, cx: &mut Context<Self>) {
        if !self
            .permissions_report
            .items
            .iter()
            .any(|item| item.state == PermissionState::Denied)
        {
            self.permissions_poll_task = None;
            return;
        }
        self.permissions_poll_task = Some(cx.spawn(async move |this, cx| {
            for _ in 0..30 {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let keep_polling = this
                    .update(cx, |this, cx| {
                        if !this.show_settings {
                            return false;
                        }
                        let updated = check_permissions();
                        let changed = updated != this.permissions_report;
                        this.permissions_report = updated;
                        if changed {
                            cx.notify();
                        }
                        this.permissions_report
                            .items
                            .iter()
                            .any(|item| item.state == PermissionState::Denied)
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        }));
    }

    pub(crate) fn sync_floating_hud(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_automation_tool.clone() else {
            self.close_floating_hud(cx);
            return;
        };
        if !self.is_executing {
            self.close_floating_hud(cx);
            return;
        }
        let dark = Theme::global(cx).is_dark();
        let snap = crate::floating_hud::HudSnapshot {
            tool_name: active.tool_name,
            action: active.action,
            started_at: active.started_at,
            language: self.language,
            dark,
        };
        if let Some(state) = &self.floating_hud_state {
            *state.lock().unwrap() = snap.clone();
            if let Some(handle) = self.floating_hud_window {
                cx.defer(move |app| {
                    let _ = handle.update(app, |_, _, cx| cx.notify());
                });
                return;
            }
        }
        let state = std::sync::Arc::new(std::sync::Mutex::new(snap));
        self.floating_hud_state = Some(state.clone());
        let stop_tx = self.floating_hud_stop_tx.clone();
        let entity = cx.entity().clone();
        cx.defer(move |app| {
            if let Ok(handle) = crate::floating_hud::open_floating_hud(state, stop_tx, app) {
                entity.update(app, |this, cx| {
                    if this.is_executing && this.active_automation_tool.is_some() {
                        this.floating_hud_window = Some(handle);
                        cx.notify();
                    } else {
                        cx.defer(move |app| {
                            let _ = handle.update(app, |_, window, _| window.remove_window());
                        });
                    }
                });
            }
        });
    }

    pub(crate) fn close_floating_hud(&mut self, cx: &mut Context<Self>) {
        self.floating_hud_state = None;
        if let Some(handle) = self.floating_hud_window.take() {
            cx.defer(move |app| {
                let _ = handle.update(app, |_, window, _| {
                    window.remove_window();
                });
            });
        }
    }

    pub fn mount_mcp_preset(&mut self, mut config: McpServerConfig, cx: &mut Context<Self>) {
        config.enabled = true;
        if let Some(existing) = self
            .preferences
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == config.id)
        {
            *existing = config.clone();
        } else {
            self.preferences.mcp_servers.push(config.clone());
        }
        self.persist_active_session();

        let manager = self.mcp_manager.clone();
        let server_id = config.id.clone();
        let server_name = config.name.clone();
        let worker = self
            .runtime
            .spawn(async move { manager.connect_server(config).await });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(tools)) => {
                        this.status_message = format!(
                            "{}: {} ({})",
                            this.tr("MCP 已挂载", "MCP mounted"),
                            server_name,
                            tools.len()
                        );
                    }
                    Ok(Err(err)) => {
                        this.permissions_notice = format!("{server_id}: {err:#}");
                    }
                    Err(err) => {
                        this.permissions_notice = format!("{server_id}: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn disconnect_mcp_server(&mut self, server_id: &str, cx: &mut Context<Self>) {
        self.mcp_manager.disconnect_server(server_id);
        if let Some(existing) = self
            .preferences
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == server_id)
        {
            existing.enabled = false;
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn permissions_settings_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> Div {
        let report = &self.permissions_report;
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
                                        if self._global_abort_hotkey.registered {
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
                                        "默认仅允许读屏与控件树查询；开启后点击/输入/热键/启动应用仍需审批确认。",
                                        "Read-only observation is always allowed; writes (click/type/hotkey/launch) require enabling this switch and approval.",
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
            );

        for item in &report.items {
            container = container
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(self.permission_row(item, is_zh, c, cx));
        }

        if !self.permissions_notice.is_empty() {
            container = container
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(
                    div()
                        .px(px(16.))
                        .py(px(10.))
                        .text_size(self.ui_text(12.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.permissions_notice.clone()),
                );
        }

        container
    }

    pub(crate) fn mcp_extensions_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> Div {
        let presets = builtin_presets();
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
                    .v_flex()
                    .px(px(16.))
                    .py(px(12.))
                    .gap(px(2.))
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
                                        "MCP 浏览器扩展生态（按需一键挂载）",
                                        "MCP Browser Extensions (One-Click Mount)",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "默认内置纯 Rust CDP 浏览器与原生桌面工具；复杂网页测试可按需挂载以下 MCP 服务（需本机 Node/npx）。",
                                "Built-in pure-Rust CDP & native desktop tools work out of the box; mount external MCP servers on demand (requires Node/npx).",
                            )),
                    ),
            );

        for preset in presets {
            let status = self.mcp_manager.status(&preset.id);
            let (badge_label, badge_bg, badge_fg, is_connected, is_connecting) = match &status {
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
                McpServerStatus::Connected { tool_count, .. } => (
                    format!("{} ({tool_count})", self.tr("已连接", "Connected")),
                    c.card_user_bg,
                    c.accent_green,
                    true,
                    false,
                ),
                McpServerStatus::Error(_) => (
                    self.tr("连接失败", "Error").to_string(),
                    c.destructive_surface,
                    c.workflow_error,
                    false,
                    false,
                ),
            };
            let detail = match &status {
                McpServerStatus::Error(err) => err.clone(),
                _ => format!("{} {}", preset.command, preset.args.join(" ")),
            };
            let preset_id = preset.id.clone();
            let preset_for_mount = preset.clone();

            container = container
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
                                                .child(preset.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .px(px(6.))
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
                                        .text_size(self.ui_text(12.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .truncate()
                                        .child(detail),
                                ),
                        )
                        .child(if is_connected {
                            Button::new(SharedString::from(format!("mcp-disconnect-{}", preset.id)))
                                .ghost()
                                .small()
                                .h(px(28.))
                                .px(px(10.))
                                .child(
                                    div()
                                        .text_size(self.ui_text(12.))
                                        .child(self.tr("断开", "Disconnect")),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.disconnect_mcp_server(&preset_id, cx);
                                }))
                        } else {
                            Button::new(SharedString::from(format!("mcp-mount-{}", preset.id)))
                                .ghost()
                                .small()
                                .h(px(28.))
                                .px(px(10.))
                                .disabled(is_connecting)
                                .child(
                                    div()
                                        .text_size(self.ui_text(12.))
                                        .child(self.tr("一键挂载", "Mount")),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mount_mcp_preset(preset_for_mount.clone(), cx);
                                }))
                        }),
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
        let Some(active) = &self.active_automation_tool else {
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
                            .child(format!(
                                "{tool_label} · {} ({}s)",
                                active.action,
                                active.started_at.elapsed().as_secs()
                            )),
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
}

#[cfg(test)]
mod tests {
    use super::{extract_automation_action, should_show_floating_stop_bar, ActiveAutomationTool};
    use serde_json::json;
    use std::time::Instant;

    #[test]
    fn extract_automation_action_filters_browser_and_desktop_only() {
        assert_eq!(
            extract_automation_action("browser", &json!({"action": "snapshot"})),
            Some("snapshot".into())
        );
        assert_eq!(
            extract_automation_action("desktop", &json!({"action": "click"})),
            Some("click".into())
        );
        assert_eq!(
            extract_automation_action("desktop", &json!({})),
            Some("run".into())
        );
        assert_eq!(
            extract_automation_action("bash", &json!({"command": "ls"})),
            None
        );
    }

    #[test]
    fn floating_stop_bar_visible_only_while_automation_is_executing() {
        let active = ActiveAutomationTool {
            tool_name: "browser".into(),
            action: "click".into(),
            started_at: Instant::now(),
        };
        assert!(should_show_floating_stop_bar(true, Some(&active)));
        assert!(!should_show_floating_stop_bar(false, Some(&active)));
        assert!(!should_show_floating_stop_bar(true, None));
    }
}
