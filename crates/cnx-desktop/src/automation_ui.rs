use super::*;
use cnx_runtime::mcp::McpServerConfig;
use cnx_runtime::tools::desktop::{
    check_permissions, open_permission_settings, request_permission, PermissionState,
};
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use std::time::Instant;

mod mcp_extensions;
mod permissions;
pub use permissions::extract_automation_target_detail;

#[derive(Clone, Debug)]
pub struct ActiveAutomationTool {
    pub tool_name: String,
    pub action: String,
    pub target_detail: String,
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
    pub registered: bool,
    #[allow(dead_code)]
    pub quick_ask_registered: bool,
    #[allow(dead_code)]
    pub voice_ptt_registered: bool,
}

#[derive(Default)]
struct SharedHotkeyState {
    abort_id: Option<u32>,
    quick_ask_id: Option<u32>,
    voice_id: Option<u32>,
    registered: bool,
    quick_ask_registered: bool,
    voice_ptt_registered: bool,
    subscribers: Vec<tokio::sync::mpsc::UnboundedSender<GlobalHotkeyEventKind>>,
}

static HOTKEY_STATE: std::sync::OnceLock<std::sync::Mutex<SharedHotkeyState>> =
    std::sync::OnceLock::new();
static HOTKEY_QUICK_ASK_ENABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static HOTKEY_VOICE_PTT_ENABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static HOTKEY_DISPATCHER_STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();

thread_local! {
    static HOTKEY_MANAGER: std::cell::RefCell<Option<GlobalHotKeyManager>> =
        const { std::cell::RefCell::new(None) };
}

impl GlobalAbortHotkey {
    pub fn register_hub(
        enable_quick_ask: bool,
        enable_voice_ptt: bool,
    ) -> (
        Self,
        tokio::sync::mpsc::UnboundedReceiver<GlobalHotkeyEventKind>,
    ) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        if crate::headless_platform::is_headless_requested() {
            return (
                Self {
                    registered: false,
                    quick_ask_registered: false,
                    voice_ptt_registered: false,
                },
                rx,
            );
        }
        HOTKEY_QUICK_ASK_ENABLED.store(enable_quick_ask, std::sync::atomic::Ordering::Release);
        HOTKEY_VOICE_PTT_ENABLED.store(enable_voice_ptt, std::sync::atomic::Ordering::Release);

        let state_mutex =
            HOTKEY_STATE.get_or_init(|| std::sync::Mutex::new(SharedHotkeyState::default()));
        let mut guard = state_mutex.lock().unwrap_or_else(|e| e.into_inner());

        HOTKEY_MANAGER.with(|slot| {
            let mut mgr_opt = slot.borrow_mut();
            if mgr_opt.is_none() {
                *mgr_opt = GlobalHotKeyManager::new().ok();
            }
            if let Some(manager) = mgr_opt.as_ref() {
                let abort_mods = if cfg!(target_os = "macos") {
                    Some(Modifiers::META | Modifiers::SHIFT)
                } else {
                    Some(Modifiers::CONTROL | Modifiers::ALT)
                };
                if guard.abort_id.is_none() {
                    let abort_hk = HotKey::new(abort_mods, Code::Escape);
                    guard.abort_id = Some(abort_hk.id());
                    guard.registered = manager.register(abort_hk).is_ok();
                }
                if enable_quick_ask && !guard.quick_ask_registered {
                    let quick_ask_hk = HotKey::new(abort_mods, Code::Space);
                    guard.quick_ask_id = Some(quick_ask_hk.id());
                    guard.quick_ask_registered = manager.register(quick_ask_hk).is_ok();
                }
                if enable_voice_ptt && !guard.voice_ptt_registered {
                    let voice_hk = HotKey::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyV);
                    guard.voice_id = Some(voice_hk.id());
                    guard.voice_ptt_registered = manager.register(voice_hk).is_ok();
                }
            }
        });

        guard.subscribers.retain(|s| !s.is_closed());
        guard.subscribers.push(tx);
        let registered = guard.registered;
        let quick_ask_registered = enable_quick_ask && guard.quick_ask_registered;
        let voice_ptt_registered = enable_voice_ptt && guard.voice_ptt_registered;
        drop(guard);

        HOTKEY_DISPATCHER_STARTED.get_or_init(|| {
            let _ = std::thread::Builder::new()
                .name("global-hotkey-hub".into())
                .spawn(move || {
                    let receiver = GlobalHotKeyEvent::receiver();
                    while let Ok(event) = receiver.recv() {
                        let Ok(mut guard) = state_mutex.lock() else {
                            continue;
                        };
                        let mapped = if guard.abort_id == Some(event.id)
                            && event.state == HotKeyState::Pressed
                        {
                            Some(GlobalHotkeyEventKind::Abort)
                        } else if guard.quick_ask_registered
                            && HOTKEY_QUICK_ASK_ENABLED.load(std::sync::atomic::Ordering::Acquire)
                            && guard.quick_ask_id == Some(event.id)
                            && event.state == HotKeyState::Pressed
                        {
                            Some(GlobalHotkeyEventKind::QuickAsk)
                        } else if guard.voice_ptt_registered
                            && HOTKEY_VOICE_PTT_ENABLED.load(std::sync::atomic::Ordering::Acquire)
                            && guard.voice_id == Some(event.id)
                        {
                            match event.state {
                                HotKeyState::Pressed => Some(GlobalHotkeyEventKind::VoicePttStart),
                                HotKeyState::Released => Some(GlobalHotkeyEventKind::VoicePttStop),
                            }
                        } else {
                            None
                        };
                        if let Some(kind) = mapped {
                            guard.subscribers.retain(|s| s.send(kind).is_ok());
                        }
                    }
                });
        });

        (
            Self {
                registered,
                quick_ask_registered,
                voice_ptt_registered,
            },
            rx,
        )
    }
}

pub fn extract_automation_action(tool_name: &str, arguments: &serde_json::Value) -> Option<String> {
    permissions::extract_automation_action_impl(tool_name, arguments)
}

pub fn should_show_floating_stop_bar(
    is_executing: bool,
    active_tool: Option<&ActiveAutomationTool>,
) -> bool {
    is_executing && active_tool.is_some()
}

impl PiDesktopApp {
    pub fn toggle_desktop_control(&mut self, cx: &mut Context<Self>) {
        self.preferences.desktop_control_enabled = !self.preferences.desktop_control_enabled;
        self.aux_ui.permissions_notice = if self.preferences.desktop_control_enabled {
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
        cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move { check_permissions() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.aux_ui.permissions_report = report;
                this.aux_ui.permissions_notice = this
                    .tr(
                        "已刷新系统权限与自动化状态。",
                        "Refreshed system permissions and automation status.",
                    )
                    .to_string();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn trigger_request_permission(&mut self, permission_id: String, cx: &mut Context<Self>) {
        match request_permission(&permission_id) {
            Ok(report) => {
                self.aux_ui.permissions_report = report;
                self.aux_ui.permissions_notice = self
                    .tr(
                        "已发起系统授权请求；若系统弹出权限框，请在授权后稍候或点击「重新检测」。",
                        "Requested system permission. After granting in the OS prompt, status will refresh automatically.",
                    )
                    .to_string();
                self.schedule_permissions_poll(cx);
            }
            Err(err) => {
                self.aux_ui.permissions_notice = format!(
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
            self.aux_ui.permissions_notice = format!(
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
            .aux_ui
            .permissions_report
            .items
            .iter()
            .any(|item| item.state == PermissionState::Denied)
        {
            self.aux_ui.permissions_poll_task = None;
            return;
        }
        self.aux_ui.permissions_poll_task = Some(cx.spawn(async move |this, cx| {
            for _ in 0..30 {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let still_open = this
                    .read_with(cx, |this, _| this.settings_ui.show_settings)
                    .unwrap_or(false);
                if !still_open {
                    break;
                }
                let updated = cx
                    .background_executor()
                    .spawn(async move { check_permissions() })
                    .await;
                let keep_polling = this
                    .update(cx, |this, cx| {
                        if !this.settings_ui.show_settings {
                            return false;
                        }
                        let changed = updated != this.aux_ui.permissions_report;
                        this.aux_ui.permissions_report = updated;
                        if changed {
                            cx.notify();
                        }
                        this.aux_ui
                            .permissions_report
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
        let Some(active) = self.native_ui.active_automation_tool.clone() else {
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
            target_detail: active.target_detail,
            started_at: active.started_at,
            language: self.language,
            dark,
        };
        if let Some(state) = &self.native_ui.floating_hud_state {
            *state.lock().unwrap_or_else(|e| e.into_inner()) = snap.clone();
            if let Some(handle) = self.native_ui.floating_hud_window {
                cx.defer(move |app| {
                    let _ = handle.update(app, |_, _, cx| cx.notify());
                });
                return;
            }
            if self.native_ui.floating_hud_opening {
                return;
            }
        }
        if self.native_ui.floating_hud_opening || self.native_ui.floating_hud_window.is_some() {
            return;
        }
        self.native_ui.floating_hud_opening = true;
        let state = std::sync::Arc::new(std::sync::Mutex::new(snap));
        self.native_ui.floating_hud_state = Some(state.clone());
        let stop_tx = self.native_ui.floating_hud_stop_tx.clone();
        let entity = cx.entity().clone();
        cx.defer(move |app| {
            let opened = crate::floating_hud::open_floating_hud(state, stop_tx, app);
            app.spawn(async move |cx| {
                let opened = opened.await;
                cx.update(|cx| {
                    entity.update(cx, |this, cx| {
                        this.native_ui.floating_hud_opening = false;
                        if let Ok(handle) = opened {
                            if this.is_executing
                                && this.native_ui.active_automation_tool.is_some()
                                && this.native_ui.floating_hud_window.is_none()
                            {
                                this.native_ui.floating_hud_window = Some(handle);
                                cx.notify();
                            } else {
                                cx.defer(move |app| {
                                    let _ =
                                        handle.update(app, |_, window, _| window.remove_window());
                                });
                            }
                        }
                    });
                });
            })
            .detach();
        });
    }

    pub(crate) fn close_floating_hud(&mut self, cx: &mut Context<Self>) {
        self.native_ui.floating_hud_opening = false;
        self.native_ui.floating_hud_state = None;
        if let Some(handle) = self.native_ui.floating_hud_window.take() {
            crate::diagnostics::record_window_lifecycle_event(
                "floating_hud_close",
                Some(format!("{:?}", handle.window_id())),
                "FloatingHud close",
            );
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
            let store = cnx_runtime::auth::CredentialStore::new(
                cnx_runtime::auth::CredentialStore::default_path(),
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
                        this.aux_ui.permissions_notice = format!("{server_id}: {err:#}");
                    }
                    Err(err) => {
                        this.aux_ui.permissions_notice = format!("{server_id}: {err}");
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
            extract_automation_action("mcp__cua-driver__get_window_state", &json!({"pid": 42})),
            Some("get_window_state".into())
        );
        assert_eq!(
            extract_automation_action("mcp__cua-driver__computer", &json!({"action": "set_value"})),
            Some("set_value".into())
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
            target_detail: String::new(),
            started_at: Instant::now(),
        };
        assert!(should_show_floating_stop_bar(true, Some(&active)));
        assert!(!should_show_floating_stop_bar(false, Some(&active)));
        assert!(!should_show_floating_stop_bar(true, None));
    }
}
