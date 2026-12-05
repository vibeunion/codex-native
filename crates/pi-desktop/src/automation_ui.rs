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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalHotkeyEventKind {
    Abort,
    QuickAsk,
    VoicePttStart,
    VoicePttStop,
}

pub struct GlobalAbortHotkey {
    _manager: Option<GlobalHotKeyManager>,
    pub registered: bool,
    pub quick_ask_registered: bool,
    pub voice_ptt_registered: bool,
}

impl GlobalAbortHotkey {
    pub fn register() -> (Self, tokio::sync::mpsc::UnboundedReceiver<()>) {
        let (hub, mut rx) = Self::register_hub(false, false);
        let (tx, legacy_rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = std::thread::Builder::new()
            .name("global-abort-hotkey-bridge".into())
            .spawn(move || {
                while let Some(ev) = rx.blocking_recv() {
                    if ev == GlobalHotkeyEventKind::Abort && tx.send(()).is_err() {
                        break;
                    }
                }
            });
        (hub, legacy_rx)
    }

    pub fn register_hub(
        enable_quick_ask: bool,
        enable_voice_ptt: bool,
    ) -> (Self, tokio::sync::mpsc::UnboundedReceiver<GlobalHotkeyEventKind>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let manager = match GlobalHotKeyManager::new() {
            Ok(manager) => manager,
            Err(_) => {
                return (
                    Self {
                        _manager: None,
                        registered: false,
                        quick_ask_registered: false,
                        voice_ptt_registered: false,
                    },
                    rx,
                );
            }
        };

        let abort_mods = if cfg!(target_os = "macos") {
            Some(Modifiers::META | Modifiers::SHIFT)
        } else {
            Some(Modifiers::CONTROL | Modifiers::ALT)
        };
        let abort_hk = HotKey::new(abort_mods, Code::Escape);
        let abort_id = abort_hk.id();
        let registered = manager.register(abort_hk).is_ok();

        let quick_ask_hk = HotKey::new(abort_mods, Code::Space);
        let quick_ask_id = quick_ask_hk.id();
        let quick_ask_registered =
            enable_quick_ask && manager.register(quick_ask_hk).is_ok();

        let voice_hk = HotKey::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyV);
        let voice_id = voice_hk.id();
        let voice_ptt_registered =
            enable_voice_ptt && manager.register(voice_hk).is_ok();

        let _ = std::thread::Builder::new()
            .name("global-hotkey-hub".into())
            .spawn(move || {
                let receiver = GlobalHotKeyEvent::receiver();
                while let Ok(event) = receiver.recv() {
                    let mapped = if event.id == abort_id && event.state == HotKeyState::Pressed {
                        Some(GlobalHotkeyEventKind::Abort)
                    } else if quick_ask_registered
                        && event.id == quick_ask_id
                        && event.state == HotKeyState::Pressed
                    {
                        Some(GlobalHotkeyEventKind::QuickAsk)
                    } else if voice_ptt_registered && event.id == voice_id {
                        match event.state {
                            HotKeyState::Pressed => Some(GlobalHotkeyEventKind::VoicePttStart),
                            HotKeyState::Released => Some(GlobalHotkeyEventKind::VoicePttStop),
                        }
                    } else {
                        None
                    };
                    if let Some(kind) = mapped {
                        if tx.send(kind).is_err() {
                            break;
                        }
                    }
                }
            });

        (
            Self {
                _manager: Some(manager),
                registered,
                quick_ask_registered,
                voice_ptt_registered,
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

        let resolved_config = if config.secret_env_bindings.is_empty() {
            config.clone()
        } else {
            let store = pi_agent_core::auth::CredentialStore::new(
                pi_agent_core::auth::CredentialStore::default_path(),
            );
            let mut secret_map = std::collections::HashMap::new();
            for secret_name in config.secret_env_bindings.values() {
                if let Ok(Some(val)) = store.get_named_secret(secret_name) {
                    secret_map.insert(secret_name.clone(), val);
                }
            }
            config.with_resolved_secrets(&secret_map)
        };

        let manager = self.mcp_manager.clone();
        let server_id = config.id.clone();
        let server_name = config.name.clone();
        let worker = self
            .runtime
            .spawn(async move { manager.connect_server(resolved_config).await });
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
        let mut servers = builtin_presets();
        for saved_srv in &self.preferences.mcp_servers {
            if let Some(pos) = servers.iter().position(|s| s.id == saved_srv.id) {
                servers[pos] = saved_srv.clone();
            } else {
                servers.push(saved_srv.clone());
            }
        }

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
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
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
                                                "MCP 扩展中心 (Stdio / Streamable HTTP & SSE)",
                                                "MCP Extensions (Stdio / Streamable HTTP & SSE)",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("mcp-deferred-toggle")
                                            .ghost()
                                            .small()
                                            .selected(self.preferences.mcp_deferred_loading)
                                            .child(self.tr(
                                                "按需延迟加载 MCP",
                                                "Deferred MCP Loading",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.preferences.mcp_deferred_loading =
                                                    !this.preferences.mcp_deferred_loading;
                                                this.mcp_notice = if this.preferences.mcp_deferred_loading {
                                                    if this.language == Language::Chinese {
                                                        format!(
                                                            "已开启按需延迟加载（超过 {} 个 MCP 工具时改用 mcp_search_tools 按需激活）",
                                                            pi_agent_core::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD
                                                        )
                                                    } else {
                                                        format!(
                                                            "Deferred MCP discovery enabled (uses mcp_search_tools above {} tools)",
                                                            pi_agent_core::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD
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
                                            .child(self.tr("从 ~/.codex 导入", "Import Codex MCP"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_codex_mcp_servers(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-add-custom-toggle")
                                            .ghost()
                                            .small()
                                            .selected(self.mcp_form_open)
                                            .child(self.tr("+ 自定义 MCP", "+ Custom MCP"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.mcp_form_open = !this.mcp_form_open;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "支持本地 Stdio 进程与远端 Streamable HTTP/SSE 服务（如 GitHub MCP），支持从 Codex 配置导入及按工具细粒度开关。",
                                "Supports local Stdio servers, remote Streamable HTTP/SSE endpoints, ~/.codex import, and per-tool toggles.",
                            )),
                    )
                    .when(!self.mcp_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(self.ui_text(12.))
                                .text_color(rgb(c.link))
                                .child(self.mcp_notice.clone()),
                        )
                    }),
            );

        if self.mcp_form_open {
            container = container
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(
                    div()
                        .v_flex()
                        .p(px(12.))
                        .gap(px(8.))
                        .bg(rgba(c.card_user_bg))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    Button::new("mcp-tr-http")
                                        .ghost()
                                        .small()
                                        .selected(
                                            self.mcp_transport
                                                == pi_agent_core::mcp::McpTransport::StreamableHttp,
                                        )
                                        .child("Streamable HTTP")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mcp_transport =
                                                pi_agent_core::mcp::McpTransport::StreamableHttp;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("mcp-tr-sse")
                                        .ghost()
                                        .small()
                                        .selected(
                                            self.mcp_transport
                                                == pi_agent_core::mcp::McpTransport::Sse,
                                        )
                                        .child("Legacy SSE")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mcp_transport =
                                                pi_agent_core::mcp::McpTransport::Sse;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("mcp-tr-stdio")
                                        .ghost()
                                        .small()
                                        .selected(
                                            self.mcp_transport
                                                == pi_agent_core::mcp::McpTransport::Stdio,
                                        )
                                        .child("Local Stdio")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mcp_transport =
                                                pi_agent_core::mcp::McpTransport::Stdio;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .child(div().w(px(140.)).child(Input::new(&self.mcp_name_input)))
                                .child(div().flex_1().child(Input::new(&self.mcp_command_or_url_input))),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .child(div().flex_1().child(Input::new(&self.mcp_args_input)))
                                .child(div().flex_1().child(Input::new(&self.mcp_header_input)))
                                .child(
                                    Button::new("mcp-save-custom")
                                        .primary()
                                        .small()
                                        .child(self.tr("连接并保存", "Connect & Save"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_custom_mcp_server_from_form(window, cx);
                                        })),
                                ),
                        ),
                );
        }

        for preset in servers {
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
                McpServerStatus::Connected {
                    tool_count,
                    resources,
                    prompts,
                    ..
                } => {
                    let mut parts = vec![format!("{tool_count}")];
                    if !resources.is_empty() {
                        parts.push(format!("{} res", resources.len()));
                    }
                    if !prompts.is_empty() {
                        parts.push(format!("{} prompts", prompts.len()));
                    }
                    (
                        format!(
                            "{} ({})",
                            self.tr("已连接", "Connected"),
                            parts.join(" · ")
                        ),
                        c.card_user_bg,
                        c.accent_green,
                        true,
                        false,
                    )
                }
                McpServerStatus::Error(_) => (
                    self.tr("连接失败", "Error").to_string(),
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
                pi_agent_core::mcp::McpTransport::StreamableHttp
                    | pi_agent_core::mcp::McpTransport::Sse
            ) && (preset.oauth.is_some()
                || matches!(&status, McpServerStatus::Error(err) if err.contains("OAuth") || err.contains("401")));
            let approval_badge = preset.default_tools_approval_mode.map(|mode| match mode {
                pi_agent_core::mcp::McpToolApprovalMode::Approve => "Auto",
                pi_agent_core::mcp::McpToolApprovalMode::Prompt => "Prompt",
                pi_agent_core::mcp::McpToolApprovalMode::Deny => "Deny",
            });
            let source_badge = preset.source.as_deref().map(|src| {
                if src.starts_with("codex_plugin:") {
                    "Plugin"
                } else if src.starts_with("workspace") {
                    "Workspace"
                } else {
                    "Codex"
                }
            });
            let detail = match &status {
                McpServerStatus::Error(err) => err.clone(),
                _ if preset.transport == pi_agent_core::mcp::McpTransport::StreamableHttp => {
                    format!("HTTP: {}", preset.url)
                }
                _ if preset.transport == pi_agent_core::mcp::McpTransport::Sse => {
                    format!("SSE: {}", preset.url)
                }
                _ => format!("{} {}", preset.command, preset.args.join(" ")),
            };
            let preset_id = preset.id.clone();
            let oauth_preset_id = preset.id.clone();
            let preset_for_mount = preset.clone();

            container = container
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(
                    div()
                        .v_flex()
                        .w_full()
                        .px(px(16.))
                        .py(px(12.))
                        .gap(px(8.))
                        .child(
                            div()
                                .h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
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
                                                        .py(px(1.))
                                                        .rounded(px(6.))
                                                        .bg(rgba(c.card_user_bg))
                                                        .text_size(px(10.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(match preset.transport {
                                                            pi_agent_core::mcp::McpTransport::StreamableHttp => "HTTP",
                                                            pi_agent_core::mcp::McpTransport::Sse => "SSE",
                                                            pi_agent_core::mcp::McpTransport::Stdio => "Stdio",
                                                        }),
                                                )
                                                .when_some(source_badge, |row, tag| {
                                                    row.child(
                                                        div()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded(px(6.))
                                                            .bg(rgba(c.shortcut_bg))
                                                            .text_size(px(10.))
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
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(tag),
                                                    )
                                                })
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
                                .child(
                                    div()
                                        .h_flex()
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
                                                .h(px(28.))
                                                .px(px(10.))
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.))
                                                        .child(self.tr("OAuth 登录", "OAuth Login")),
                                                )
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
                                            Button::new(SharedString::from(format!(
                                                "mcp-mount-{}",
                                                preset.id
                                            )))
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
                                        })
                                        .child({
                                            let inspect_id = preset.id.clone();
                                            let inspected = self.mcp_inspector_server_id.as_deref()
                                                == Some(preset.id.as_str());
                                            Button::new(SharedString::from(format!(
                                                "mcp-inspect-{}",
                                                preset.id
                                            )))
                                            .ghost()
                                            .small()
                                            .h(px(28.))
                                            .px(px(8.))
                                            .selected(inspected)
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .child(self.tr("调试", "Inspect")),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_mcp_inspector(inspect_id.clone(), cx);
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
                                            .h(px(28.))
                                            .px(px(8.))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .child(self.tr("重启", "Restart")),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.restart_mcp_server(&restart_id, cx);
                                            }))
                                        }),
                                ),
                        )
                        .when(!connected_tools.is_empty(), |col| {
                            col.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(connected_tools.into_iter().map(|t| {
                                        let enabled = !preset.disabled_tools.iter().any(|d| d == &t.name);
                                        let sid = preset.id.clone();
                                        let tname = t.name.clone();
                                        Button::new(format!("mcp-tool-{}-{}", preset.id, t.name))
                                            .ghost()
                                            .small()
                                            .h(px(22.))
                                            .px(px(6.))
                                            .selected(enabled)
                                            .child(t.name)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_mcp_disabled_tool(&sid, &tname, cx);
                                            }))
                                    })),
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
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("资源:", "Resources:")),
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
                                                    this.drafts.insert(this.session.id.clone(), next);
                                                    this.focus_composer(window, cx);
                                                }))
                                                .into_any_element(),
                                            Button::new(format!("mcp-res-prev-{}-{}", preview_sid, preview_uri))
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
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("提示词:", "Prompts:")),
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
                                                this.drafts
                                                    .insert(this.session.id.clone(), token.clone());
                                                this.focus_composer(window, cx);
                                            }))
                                    })),
                            )
                        })
                        .when(
                            self.mcp_inspector_server_id.as_deref() == Some(preset.id.as_str()),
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
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(
                                                    div().flex_1().child(
                                                        gpui_kit::component::input::Input::new(
                                                            &self.mcp_inspector_tool_input,
                                                        ),
                                                    ),
                                                )
                                                .child(
                                                    Button::new(format!(
                                                        "mcp-run-tool-{}",
                                                        preset.id
                                                    ))
                                                    .primary()
                                                    .xsmall()
                                                    .child(self.tr("执行工具", "Call Tool"))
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
                                                    &self.mcp_inspector_args_input,
                                                )
                                                .h_full(),
                                            ),
                                        )
                                        .when(!self.mcp_inspector_output.is_empty(), |box_div| {
                                            box_div.child(
                                                div()
                                                    .p_2()
                                                    .rounded(px(6.))
                                                    .bg(rgba(c.card_user_bg))
                                                    .text_size(px(11.))
                                                    .font_family(cx.theme().mono_font_family.clone())
                                                    .child(self.mcp_inspector_output.clone()),
                                            )
                                        })
                                        .when_some(
                                            self.mcp_resource_preview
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
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(
                                                    div().flex_1().child(
                                                        gpui_kit::component::input::Input::new(
                                                            &self.mcp_secret_env_key_input,
                                                        ),
                                                    ),
                                                )
                                                .child(
                                                    div().flex_1().child(
                                                        gpui_kit::component::input::Input::new(
                                                            &self.mcp_secret_name_input,
                                                        ),
                                                    ),
                                                )
                                                .child(
                                                    Button::new(format!(
                                                        "mcp-bind-sec-{}",
                                                        preset.id
                                                    ))
                                                    .outline()
                                                    .xsmall()
                                                    .child(self.tr("绑定密钥", "Bind Secret"))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.bind_mcp_secret_env(
                                                                &bind_id, window, cx,
                                                            );
                                                        },
                                                    )),
                                                ),
                                        )
                                        .when(!preset.secret_env_bindings.is_empty(), |box_div| {
                                            let unbind_sid = preset.id.clone();
                                            box_div.child(
                                                div()
                                                    .h_flex()
                                                    .flex_wrap()
                                                    .gap(px(4.))
                                                    .children(
                                                        preset.secret_env_bindings.iter().map(
                                                            |(env_k, sec_v)| {
                                                                let s = unbind_sid.clone();
                                                                let k = env_k.clone();
                                                                Button::new(format!(
                                                                    "mcp-sec-chip-{s}-{env_k}"
                                                                ))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(format!("{env_k}←{sec_v} ×"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.unbind_mcp_secret_env(
                                                                            &s, &k, cx,
                                                                        );
                                                                    },
                                                                ))
                                                            },
                                                        ),
                                                    ),
                                            )
                                        }),
                                )
                            },
                        ),
                );
        }

        container
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child({
                let is_zh = self.language == Language::Chinese;
                let active_cat = self.mcp_catalog_category.clone();
                let catalog = pi_agent_core::mcp::builtin_catalog();
                let categories = [
                    "All",
                    "Browser",
                    "Git & Issues",
                    "Database",
                    "Docs & Search",
                    "DevOps & Design",
                ];
                let existing_ids: std::collections::HashSet<&str> = self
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
                    .collect_mcp_targets(&self.mcp_registry_results)
                    .len();

                div()
                    .v_flex()
                    .px(px(16.))
                    .py(px(12.))
                    .gap(px(8.))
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
                                        "分类 MCP 模板市场 & GitHub 社区目录",
                                        "Curated MCP Catalog & GitHub Community Registry",
                                    )),
                            )
                            .when(mcp_untranslated_count > 0 || self.skill_translate_busy, |row| {
                                let lbl = if self.skill_translate_busy {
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
                                        .disabled(self.skill_translate_busy)
                                        .child(lbl)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.translate_mcp_registry_results(cx);
                                        })),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .children(categories.into_iter().map(|cat| {
                                let selected = active_cat == cat;
                                let cat_label = pi_agent_core::mcp::localized_mcp_category_label(cat, is_zh);
                                Button::new(format!("mcp-cat-{cat}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(selected)
                                    .child(cat_label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.mcp_catalog_category = cat.to_string();
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .children(filtered.into_iter().map(|entry| {
                                let installed = existing_ids.contains(entry.config.id.as_str());
                                let eid = entry.config.id.clone();
                                let ename = entry.localized_name(is_zh).to_string();
                                let edesc = entry.localized_description(is_zh).to_string();
                                let ecat = entry.localized_category(is_zh).to_string();
                                let env_hint_line = if entry.env_hints.is_empty() {
                                    None
                                } else {
                                    Some(format!(
                                        "{}: {}",
                                        self.tr("需配置环境变量", "Env"),
                                        entry.env_hints.join(", ")
                                    ))
                                };
                                let entry_clone = entry.clone();
                                div()
                                    .w(px(268.))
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
                                                    .line_height(px(16.))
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
                                        div()
                                            .h_flex()
                                            .justify_end()
                                            .child(
                                                Button::new(format!("mcp-cat-add-{eid}"))
                                                    .secondary()
                                                    .xsmall()
                                                    .selected(installed)
                                                    .child(if installed {
                                                        self.tr("✓ 已添加", "✓ Added")
                                                    } else {
                                                        self.tr("+ 添加", "+ Add")
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.install_mcp_catalog_entry(
                                                            entry_clone.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.mcp_registry_search_input)))
                            .child(
                                Button::new("mcp-gh-search-btn")
                                    .primary()
                                    .small()
                                    .disabled(self.mcp_registry_loading)
                                    .child(if self.mcp_registry_loading {
                                        self.tr("搜索中…", "Searching…")
                                    } else {
                                        self.tr("搜 GitHub MCP", "Search GitHub")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.search_github_mcp_registry(cx);
                                    })),
                            ),
                    )
                    .when(!self.mcp_registry_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.mcp_registry_notice.clone()),
                        )
                    })
                    .when(!self.mcp_registry_results.is_empty(), |col| {
                        col.children(self.mcp_registry_results.iter().take(8).map(|entry| {
                            let id = entry.config.id.clone();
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
                                        })),
                                )
                        }))
                    })
            })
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
