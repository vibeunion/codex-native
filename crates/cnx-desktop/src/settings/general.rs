use super::*;

impl PiDesktopApp {
    pub(super) fn general_settings(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let context_summary = {
            let (mut parts, has_ignore) = self.cached_general_context_summary(cx);
            if has_ignore {
                parts.push(".cnxignore".into());
            }
            if parts.is_empty() {
                self.tr(
                    "未检测到（可运行 /init 生成）",
                    "None (run /init to create)",
                )
                .to_string()
            } else {
                parts.join(", ")
            }
        };
        let general_card = card(c)
            .child(setting_row(
                self.tr("界面语言", "Interface language"),
                self.tr(
                    "选择应用 UI 的显示语言。",
                    "Choose the display language for the app UI.",
                ),
                SettingsSelect::new(
                    "settings-general-language",
                    settings_select(
                        Select::new(&self.settings_ui.settings_general_language),
                        self.ui_text(14.),
                        c,
                    )
                    .w_full()
                    .focus_ring(false)
                    .accessibility_label(self.tr("界面语言", "Interface language")),
                    c,
                    self.preferences.reduced_motion,
                )
                .w(px(208.))
                .into_any_element(),
                // The reference default row retains its 192px column below sm.
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("系统桌面通知", "Desktop notifications"),
                self.tr(
                    "后台任务完成或等待工具审批时发送系统通知。",
                    "Send OS notifications when a task completes or requests approval.",
                ),
                SettingsSwitch::new(
                    "desktop-notifications",
                    self.preferences.desktop_notifications_enabled,
                    self.preferences.reduced_motion,
                    self.tr("系统桌面通知", "Desktop notifications").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.desktop_notifications_enabled = *checked;
                        this.persist_active_session();
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("防止系统休眠", "Prevent system sleep"),
                if cfg!(target_os = "windows") {
                    self.tr(
                        "通过系统电源状态断言 (SetThreadExecutionState) 阻止系统空闲休眠，确保远程控制或后台长任务不中断。",
                        "Prevent idle OS sleep via Windows power execution state while remote control or long tasks run.",
                    )
                } else if cfg!(target_os = "macos") {
                    self.tr(
                        "通过 PID 绑定的 caffeinate 阻止系统空闲休眠，确保远程控制或后台长任务不中断。",
                        "Prevent idle OS sleep via PID-bound caffeinate while remote control or long tasks run.",
                    )
                } else {
                    self.tr(
                        "通过 systemd-inhibit 阻止系统空闲休眠，确保远程控制或后台长任务不中断。",
                        "Prevent idle OS sleep via systemd-inhibit while remote control or long tasks run.",
                    )
                },
                SettingsSwitch::new(
                    "keep-mac-awake",
                    self.preferences.keep_awake_enabled,
                    self.preferences.reduced_motion,
                    self.tr("防止系统休眠", "Prevent system sleep").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.toggle_keep_awake_enabled(*checked, cx);
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("原生联网搜索", "Built-in Web Search"),
                self.tr(
                    "在 OpenAI Responses 请求中启用内置网页搜索。",
                    "Attach built-in web search on supported Responses requests.",
                ),
                SettingsSwitch::new(
                    "web-search-enabled",
                    self.preferences.web_search_enabled,
                    self.preferences.reduced_motion,
                    self.tr("原生联网搜索", "Built-in Web Search").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.web_search_enabled = *checked;
                        this.persist_active_session();
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("上下文超 80% 自动压缩", "Auto-compact context at 80%"),
                self.tr(
                    "当上下文估计用量达到模型窗口 80% 时自动折叠旧轮次。",
                    "Automatically compact older turns when estimated context reaches 80%.",
                ),
                SettingsSwitch::new(
                    "auto-compact-enabled",
                    self.preferences.auto_compact_enabled,
                    self.preferences.reduced_motion,
                    self.tr("自动压缩上下文", "Auto-compact context").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.auto_compact_enabled = *checked;
                        this.persist_active_session();
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr(
                    "输入框下一步预测 (Composer Predictions)",
                    "Composer Predictions",
                ),
                self.tr(
                    "回合结束后基于工作区变更与诊断自动生成灰字下一步提示，按 Tab 填入可编辑草稿。",
                    "Suggest next follow-up prompt after a turn; press Tab to accept into editable draft.",
                ),
                SettingsSwitch::new(
                    "composer-predictions-enabled",
                    self.preferences.composer_predictions_enabled,
                    self.preferences.reduced_motion,
                    self.tr("输入框下一步预测", "Composer Predictions").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.composer_predictions_enabled = *checked;
                        if !*checked {
                            this.overlay_ui.composer_prediction = None;
                        }
                        this.persist_active_session();
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr(
                    "输入草稿拼写与围栏检查 (Draft Lint & Spellcheck)",
                    "Draft Lint & Spellcheck",
                ),
                self.tr(
                    "实时检查输入草稿中的常见命令拼写笔误与未闭合 Markdown 代码围栏。",
                    "Check composer draft for common CLI typos and unclosed Markdown code fences.",
                ),
                SettingsSwitch::new(
                    "draft-spellcheck-enabled",
                    self.preferences.draft_spellcheck_enabled,
                    self.preferences.reduced_motion,
                    self.tr("输入草稿拼写检查", "Draft spellcheck").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.draft_spellcheck_enabled = *checked;
                        this.persist_active_session();
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr(
                    "固定 PR / MR 评审至左侧导航栏",
                    "Pin PR / MR Review to Left Sidebar",
                ),
                self.tr(
                    "在左侧主导航显示工作区 PR / MR 评审入口（默认仅在需要时从工作区上下文打开）。",
                    "Show the workspace PR / MR review entry in the primary left navigation bar.",
                ),
                SettingsSwitch::new(
                    "pin-code-review-nav",
                    self.is_code_review_nav_pinned(),
                    self.preferences.reduced_motion,
                    self.tr("固定 PR / MR 评审", "Pin PR / MR Review").into(),
                    cx.listener(|this, _, _, cx| {
                        this.toggle_pin_code_review_nav(cx);
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr(
                    "数字导航快捷键 (⌘1–9 / Ctrl+1–9)",
                    "Numbered Navigation Shortcuts (⌘1–9 / Ctrl+1–9)",
                ),
                self.tr(
                    "选择按下修饰键加数字 1–9 时快速切换最近会话线程、右侧工作面板标签页，或禁用。",
                    "Choose whether ⌘1–9 / Ctrl+1–9 switches recent threads, right-panel tabs, or is disabled.",
                ),
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(desktop_state::NavNumberShortcutTarget::ALL.into_iter().map(|target| {
                        let (zh, en) = target.label_zh_en();
                        let active = self.preferences.nav_number_shortcut_target == target;
                        Button::new(format!("settings-nav-num-{target:?}"))
                            .ghost()
                            .small()
                            .selected(active)
                            .child(if self.language == Language::Chinese { zh } else { en })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.preferences.nav_number_shortcut_target = target;
                                this.persist_active_session();
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("窗口抓图会话路由", "Window capture routing"),
                self.tr(
                    "控制全局应用窗口抓图附加到当前会话还是新建独立会话（自动模式下 60 秒内活跃则留当前会话）。",
                    "Route captured application windows to the active thread if used within 60s, or start a new thread.",
                ),
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(desktop_state::WindowCaptureDestination::ALL.into_iter().map(|dest| {
                        let (zh, en) = dest.label_zh_en();
                        let active = self.preferences.window_capture_destination == dest;
                        Button::new(format!("settings-wincap-dest-{dest:?}"))
                            .ghost()
                            .small()
                            .selected(active)
                            .child(if self.language == Language::Chinese { zh } else { en })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.preferences.window_capture_destination = dest;
                                this.persist_active_session();
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("工作区上下文", "Workspace context"),
                self.tr(
                    "自动发现根目录 AGENTS.md / CLAUDE.md 指令与 .cnxignore 搜索忽略规则。",
                    "Auto-discovers AGENTS.md / CLAUDE.md instructions and .cnxignore search rules.",
                ),
                div()
                    .text_size(self.ui_text(13.))
                    .text_color(rgba(c.foreground_subtle))
                    .truncate()
                    .child(context_summary)
                    .into_any_element(),
                false,
                c,
            ))
            .when(cfg!(target_os = "windows"), |view| {
                let installed_dir = {
                    let mut cache = self.caches.install_info_cache.borrow_mut();
                    let now = std::time::Instant::now();
                    if let Some((ts, dir_opt)) = cache.as_ref() {
                        if now.duration_since(*ts) < std::time::Duration::from_secs(10) {
                            dir_opt.clone()
                        } else {
                            let placeholder = dir_opt.clone();
                            *cache = Some((now, placeholder.clone()));
                            drop(cache);
                            cx.spawn(async move |this, cx| {
                                let res = cx
                                    .background_executor()
                                    .spawn(async move {
                                        installer::InstallInfo::new()
                                            .ok()
                                            .filter(|info| info.executable_path.exists())
                                            .map(|info| info.install_dir)
                                    })
                                    .await;
                                let _ = this.update(cx, |this, cx| {
                                    let mut cache = this.caches.install_info_cache.borrow_mut();
                                    let changed = cache
                                        .as_ref()
                                        .is_none_or(|(_, prev)| prev != &res);
                                    *cache = Some((std::time::Instant::now(), res));
                                    if changed {
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                            placeholder
                        }
                    } else {
                        *cache = Some((now, None));
                        drop(cache);
                        cx.spawn(async move |this, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move {
                                    installer::InstallInfo::new()
                                        .ok()
                                        .filter(|info| info.executable_path.exists())
                                        .map(|info| info.install_dir)
                                })
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                let mut cache = this.caches.install_info_cache.borrow_mut();
                                let changed = cache
                                    .as_ref()
                                    .is_none_or(|(_, prev)| prev != &res);
                                *cache = Some((std::time::Instant::now(), res));
                                if changed {
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                        None
                    }
                };
                let install_desc = match installed_dir {
                    Some(dir) => format!(
                        "{}: {}",
                        self.tr("已安装至", "Installed at"),
                        dir.display()
                    ),
                    None => self
                        .tr(
                            "当前以便携模式运行，可通过安装程序或下方按钮修复快捷方式与 PATH。",
                            "Running in portable mode. Repair shortcuts and PATH integration below.",
                        )
                        .to_string(),
                };
                view.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("Windows 安装与系统集成", "Windows installation"),
                        install_desc,
                        SettingsCommand::new(
                            "install-shortcuts-cmd",
                            settings_secondary_button(
                                "install",
                                if self.native_ui.windows_shortcuts_installing {
                                    self.tr("正在安装/修复…", "Repairing…")
                                } else {
                                    self.tr("安装或修复快捷方式", "Install or repair shortcuts")
                                },
                                Glyph::Download,
                                self.ui_text(14.),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.native_ui.windows_shortcuts_installing {
                                    return;
                                }
                                this.native_ui.windows_shortcuts_installing = true;
                                this.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
                                cx.notify();
                                let is_zh = this.language == Language::Chinese;
                                let task = cx
                                    .background_executor()
                                    .spawn(async move { installer::repair_shortcuts_for_current_exe(is_zh) });
                                cx.spawn(async move |this, cx| {
                                    let result = task.await;
                                    let _ = this.update(cx, |this, cx| {
                                        this.native_ui.windows_shortcuts_installing = false;
                                        match result {
                                            Ok(summary_msg) => {
                                                this.settings_ui.settings_error.clear();
                                                if let Ok(exe) = std::env::current_exe() {
                                                    if let Some(dir) = exe.parent() {
                                                        this.native_ui.coreutils_status =
                                                            installer::windows_tools::detect_coreutils_status(dir);
                                                    }
                                                }
                                                let msg = summary_msg;
                                                this.status_message = msg.clone();
                                                this.push_toast(
                                                    crate::toast_stack::ToastKind::Success,
                                                    this.tr("快捷方式已就绪", "Shortcuts Ready").to_string(),
                                                    Some(msg),
                                                    cx,
                                                );
                                            }
                                            Err(error) => {
                                                let msg = if this.language == Language::Chinese {
                                                    format!(
                                                        "安装或修复快捷方式失败：{error}。请检查系统开始菜单/桌面目录写入权限或安全软件拦截后重试。"
                                                    )
                                                } else {
                                                    format!(
                                                        "Failed to install or repair shortcuts: {error}. Check Start Menu / Desktop permissions and retry."
                                                    )
                                                };
                                                this.settings_ui.settings_error = msg.clone();
                                                this.push_toast(
                                                    crate::toast_stack::ToastKind::Error,
                                                    this.tr("快捷方式修复失败", "Shortcut Repair Failed")
                                                        .to_string(),
                                                    Some(msg),
                                                    cx,
                                                );
                                            }
                                        }
                                        this.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                            CommandKind::Neutral,
                            c,
                            self.preferences.reduced_motion,
                        )
                        .disabled(self.native_ui.windows_shortcuts_installing)
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        "Coreutils (microsoft/coreutils)",
                        self.native_ui.coreutils_status.status_summary(self.language),
                        SettingsCommand::new(
                            "open-coreutils-repo-cmd",
                            settings_secondary_button(
                                "open-coreutils-repo",
                                self.tr("项目主页", "Repository"),
                                Glyph::ExternalLink,
                                self.ui_text(14.),
                            )
                            .tooltip(installer::windows_tools::COREUTILS_REPO_URL)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let url = installer::windows_tools::COREUTILS_REPO_URL;
                                match crate::open_external::open_external_url(url) {
                                    Ok(()) => {
                                        this.settings_ui.settings_error.clear();
                                        let msg = if this.language == Language::Chinese {
                                            format!("已在系统默认浏览器打开：{url}")
                                        } else {
                                            format!("Opened in default browser: {url}")
                                        };
                                        this.status_message = msg.clone();
                                        this.push_toast(
                                            crate::toast_stack::ToastKind::Info,
                                            this.tr("正在打开项目主页", "Opening Repository")
                                                .to_string(),
                                            Some(msg),
                                            cx,
                                        );
                                    }
                                    Err(err) => {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            url.to_string(),
                                        ));
                                        let msg = if this.language == Language::Chinese {
                                            format!(
                                                "无法自动唤起默认浏览器（{err}），已将链接复制到剪贴板：{url}"
                                            )
                                        } else {
                                            format!(
                                                "Could not launch default browser ({err}); copied URL to clipboard: {url}"
                                            )
                                        };
                                        this.settings_ui.settings_error = msg.clone();
                                        this.push_toast(
                                            crate::toast_stack::ToastKind::Error,
                                            this.tr("打开浏览器失败", "Browser Launch Failed")
                                                .to_string(),
                                            Some(msg),
                                            cx,
                                        );
                                    }
                                }
                                this.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
                                cx.notify();
                            })),
                            CommandKind::Neutral,
                            c,
                            self.preferences.reduced_motion,
                        )
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("Coreutils 用户 PATH 注入", "Coreutils User PATH"),
                        self.tr(
                            "默认不写入 HKCU\\Environment\\Path，仅注入内置 Agent Shell 进程环境；如需撤销旧版本写入的条目可点击右侧按钮。",
                            "Not written to HKCU\\Environment\\Path by default; injected only into the Agent Shell process. Remove legacy entries here.",
                        ),
                        SettingsCommand::new(
                            "remove-coreutils-path-cmd",
                            settings_secondary_button(
                                "remove-coreutils-path",
                                self.tr("从用户 PATH 移除", "Remove from user PATH"),
                                Glyph::Trash,
                                self.ui_text(14.),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                match installer::remove_bundled_coreutils_from_user_path() {
                                    Ok(_) => {
                                        let msg = if this.language == Language::Chinese {
                                            "已从用户 PATH 移除内置 Coreutils 条目。".to_string()
                                        } else {
                                            "Removed bundled Coreutils from the user PATH.".to_string()
                                        };
                                        this.status_message = msg.clone();
                                        this.push_toast(
                                            crate::toast_stack::ToastKind::Success,
                                            this.tr("PATH 已清理", "PATH Updated").to_string(),
                                            Some(msg),
                                            cx,
                                        );
                                    }
                                    Err(err) => {
                                        let msg = format!("移除 PATH 条目失败：{err:#}");
                                        this.settings_ui.settings_error = msg.clone();
                                        this.push_toast(
                                            crate::toast_stack::ToastKind::Error,
                                            this.tr("PATH 清理失败", "PATH Cleanup Failed")
                                                .to_string(),
                                            Some(msg),
                                            cx,
                                        );
                                    }
                                }
                                this.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
                                cx.notify();
                            })),
                            CommandKind::Neutral,
                            c,
                            self.preferences.reduced_motion,
                        )
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("Agent Shell 运行时", "Agent Shell Runtime"),
                        installer::windows_tools::agent_shell_runtime_summary(self.language),
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(rgba(c.card_user_bg))
                            .text_size(self.ui_text(12.))
                            .text_color(rgb(c.accent_green))
                            .child("brush-core · Direct argv")
                            .into_any_element(),
                        false,
                        c,
                    ))
            });
        let security_card = card(c)
            .child(setting_row(
                self.tr("OS 级执行沙箱", "OS Execution Sandbox"),
                self.tr(
                    "通过 macOS Seatbelt、Linux Bubblewrap/Landlock 或 Windows 受限令牌 + Job Object 限制 shell 命令权限与边界。",
                    "Enforce OS-level process & write boundaries (macOS Seatbelt / Linux bwrap & Landlock / Windows Restricted Token + JobObject).",
                ),
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(cnx_runtime::SandboxMode::ALL.into_iter().map(|mode| {
                        let lbl = if self.language == Language::Chinese {
                            mode.label_zh()
                        } else {
                            mode.label_en()
                        };
                        let active = self.preferences.sandbox_mode == mode;
                        Button::new(format!("settings-sandbox-{mode:?}"))
                            .ghost()
                            .small()
                            .selected(active)
                            .child(lbl)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_sandbox_mode(mode, cx);
                            }))
                    }))
                    .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("沙箱允许联网", "Sandbox network access"),
                self.tr(
                    "关闭后将在沙箱内禁用外网连接（只读/工作区可写模式生效）。",
                    "Disable outbound network access inside Read-Only / Workspace-Write sandboxes.",
                ),
                SettingsSwitch::new(
                    "sandbox-allow-network",
                    self.preferences.sandbox_allow_network,
                    self.preferences.reduced_motion,
                    self.tr("沙箱允许联网", "Sandbox network access").into(),
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.set_sandbox_allow_network(*checked, cx);
                    }),
                )
                .into_any_element(),
                false,
                c,
            ))
            .when(self.preferences.sandbox_allow_network, |col| {
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("沙箱出站域名白名单", "Sandbox domain allowlist"),
                        self.tr(
                            "留空允许全部联网；填写后通过本地代理拦截非白名单域名（如 github.com, *.npmjs.org）。",
                            "Leave empty to allow all domains, or enter comma-separated allowlist rules enforced via local filter proxy.",
                        ),
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .w(px(280.))
                            .when_some(self.policy_hooks.inputs.as_ref(), |row, ph_inputs| {
                                row.child(div().flex_1().child(self.settings_field(&ph_inputs.sandbox_domains_input, c)))
                            })
                            .child(
                                Button::new("apply-sandbox-domains")
                                    .secondary()
                                    .small()
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .child(self.tr("应用", "Apply"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.apply_sandbox_allowed_domains(cx);
                                    })),
                            )
                            .into_any_element(),
                        false,
                        c,
                    ))
            })
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("沙箱执行后端", "Sandbox Backend"),
                self.tr(
                    "选择本地 OS 隔离（Seatbelt / bwrap / Landlock / Windows 受限进程）或一次性容器（docker/podman run --rm）。",
                    "Choose local OS enforcement (Seatbelt / bwrap / Landlock / Windows Restricted Process) or ephemeral container (docker/podman --rm).",
                ),
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(cnx_runtime::SandboxBackend::ALL.into_iter().map(|backend| {
                        let lbl = if self.language == Language::Chinese {
                            backend.label_zh()
                        } else {
                            backend.label_en()
                        };
                        let active = self.preferences.sandbox_backend == backend;
                        Button::new(format!("settings-sb-backend-{backend:?}"))
                            .ghost()
                            .small()
                            .selected(active)
                            .child(lbl)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_sandbox_backend(backend, cx);
                            }))
                    }))
                    .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child({
                let is_zh = self.language == Language::Chinese;
                let sb_cfg = self.effective_sandbox_config();
                let unisolated = sb_cfg.mode == cnx_runtime::SandboxMode::FullAccess;
                let degraded = cnx_runtime::is_sandbox_degraded(sb_cfg.clone());
                let warn_status = unisolated || degraded;
                let summary = cnx_runtime::sandbox_status_summary(sb_cfg.clone(), is_zh);
                let configured_mode = self.preferences.sandbox_mode;
                let mode_overridden = sb_cfg.mode != configured_mode;
                let mut probe_cfg = sb_cfg.clone();
                probe_cfg.mode = cnx_runtime::SandboxMode::WorkspaceWrite;
                let host_capability = cnx_runtime::sandbox_status_summary(probe_cfg, is_zh);
                let eff_policy = self.effective_policy_profile_for_session(&self.session.id);
                let plan_active = self.plan_mode_sessions.contains(&self.session.id);
                let override_reason = if eff_policy == cnx_runtime::PolicyProfile::PiUnrestricted
                    && sb_cfg.mode == cnx_runtime::SandboxMode::FullAccess
                {
                    self.tr(
                        "原因：当前处于 YOLO 免审批策略，会将沙箱自动提升为「完全访问（无沙箱隔离）」。",
                        "Cause: Active YOLO unrestricted approval policy promotes sandbox mode to Full Access (unisolated).",
                    )
                } else if plan_active && sb_cfg.mode == cnx_runtime::SandboxMode::ReadOnly {
                    self.tr(
                        "原因：当前会话处于计划模式（Plan Mode），强制锁定为只读沙箱。",
                        "Cause: Active session is in Plan Mode, enforcing a Read-Only sandbox.",
                    )
                } else if self.session.sandbox_mode_override.is_some() {
                    self.tr(
                        "原因：当前会话单独设置了沙箱模式覆写。",
                        "Cause: Current session has an explicit sandbox mode override.",
                    )
                } else {
                    self.tr(
                        "原因：当前工作区在「当前项目覆写」中单独指定了沙箱模式。",
                        "Cause: Current workspace specifies a project-level sandbox override.",
                    )
                };
                let cfg_lbl = if is_zh {
                    configured_mode.label_zh()
                } else {
                    configured_mode.label_en()
                };
                let eff_lbl = if is_zh {
                    sb_cfg.mode.label_zh()
                } else {
                    sb_cfg.mode.label_en()
                };
                let mismatch_headline = if is_zh {
                    format!("全局配置为「{cfg_lbl}」，但当前实际生效为「{eff_lbl}」")
                } else {
                    format!("Configured as \"{cfg_lbl}\", but currently effective as \"{eff_lbl}\"")
                };
                let host_cap_line = if is_zh {
                    format!("本机可用底层隔离机制：{host_capability}")
                } else {
                    format!("Available OS isolation backend: {host_capability}")
                };

                div()
                    .v_flex()
                    .w_full()
                    .child(setting_row(
                        self.tr("当前隔离后端状态", "Active Enforcement Backend"),
                        self.tr(
                            "展示当前操作系统实际生效的沙箱机制与降级检测状态。",
                            "Live OS-level sandbox enforcement and degradation status.",
                        ),
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(rgba(if warn_status {
                                c.destructive_surface
                            } else {
                                c.card_user_bg
                            }))
                            .text_size(self.ui_text(12.))
                            .font_medium()
                            .text_color(rgb(if warn_status {
                                c.workflow_error
                            } else {
                                c.accent_green
                            }))
                            .child(summary)
                            .into_any_element(),
                        false,
                        c,
                    ))
                    .when(mode_overridden, |col| {
                        let can_restore_isolation = unisolated
                            && configured_mode != cnx_runtime::SandboxMode::FullAccess;
                        col.child(
                            div()
                                .id("sandbox-effective-mismatch-banner")
                                .mx_4()
                                .mb_3()
                                .p_3()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(rgb(if unisolated {
                                    c.workflow_error
                                } else {
                                    c.link
                                }))
                                .bg(rgba(if unisolated {
                                    c.destructive_surface
                                } else {
                                    c.card_user_bg
                                }))
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .v_flex()
                                        .flex_1()
                                        .min_w(px(240.))
                                        .gap(px(3.))
                                        .child(
                                            div()
                                                .text_size(self.ui_text(12.5))
                                                .font_semibold()
                                                .text_color(rgb(if unisolated {
                                                    c.workflow_error
                                                } else {
                                                    c.text_primary
                                                }))
                                                .child(mismatch_headline),
                                        )
                                        .child(
                                            div()
                                                .text_size(self.ui_text(12.))
                                                .text_color(rgb(c.text_primary))
                                                .child(override_reason),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(host_cap_line),
                                        ),
                                )
                                .when(can_restore_isolation, |banner| {
                                    banner.child(
                                        Button::new("restore-sandbox-isolation")
                                            .primary()
                                            .small()
                                            .child(self.tr("恢复沙箱隔离", "Restore Sandbox Isolation"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.preferences.policy_profile
                                                    == cnx_runtime::PolicyProfile::PiUnrestricted
                                                {
                                                    this.preferences.policy_profile =
                                                        cnx_runtime::PolicyProfile::PiBalanced;
                                                }
                                                if this.project_overrides.policy_profile
                                                    == Some(cnx_runtime::PolicyProfile::PiUnrestricted)
                                                {
                                                    this.project_overrides.policy_profile = None;
                                                }
                                                if this.project_overrides.sandbox_mode
                                                    == Some(cnx_runtime::SandboxMode::FullAccess)
                                                {
                                                    this.project_overrides.sandbox_mode = None;
                                                }
                                                this.session.policy_profile_override = None;
                                                this.session.sandbox_mode_override = None;
                                                let sid = this.session.id.clone();
                                                if let Some(sum) = this.session_summaries.get_mut(&sid) {
                                                    sum.policy_profile_override = None;
                                                    sum.sandbox_mode_override = None;
                                                }
                                                this.persist_active_session();
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                    })
            });
        let has_any_project_override = self.project_overrides.reasoning_effort.is_some()
            || self.project_overrides.sandbox_mode.is_some()
            || self.project_overrides.model.is_some()
            || self.project_overrides.policy_profile.is_some();
        let overrides_card = card(c)
            .border_color(rgba((c.link << 8) | 0x66))
            .child(
                div()
                    .px_4()
                    .py_3()
                    .bg(rgba((c.link << 8) | 0x10))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w(px(220.))
                            .gap(px(4.))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_semibold()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr("当前项目覆写", "Project Overrides")),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgba((c.link << 8) | 0x22))
                                            .text_size(px(11.))
                                            .font_medium()
                                            .text_color(rgb(c.link))
                                            .child(format!(
                                                "{} · {}",
                                                self.tr("仅当前工作区生效", "Workspace Scoped"),
                                                self.workspace_name()
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "以下覆写仅作用于当前工作区仓库，不会改动其他项目的全局默认配置；选择「继承全局」即可回退。",
                                        "These overrides apply only to the active workspace repository without altering global defaults.",
                                    )),
                            ),
                    )
                    .when(has_any_project_override, |hdr| {
                        hdr.child(
                            Button::new("proj-overrides-reset-all")
                                .secondary()
                                .xsmall()
                                .child(self.tr("全部恢复继承全局", "Reset All to Global"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.project_overrides.reasoning_effort = None;
                                    this.project_overrides.sandbox_mode = None;
                                    this.project_overrides.model = None;
                                    this.project_overrides.policy_profile = None;
                                    this.persist_active_session();
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("项目默认思考深度", "Project reasoning effort"),
                self.tr("覆写当前项目的 Reasoning Effort。", "Override reasoning effort for this project."),
                {
                    let app = cx.entity().downgrade();
                    let is_zh = self.language == Language::Chinese;
                    let current = self.project_overrides.reasoning_effort;
                    let lbl = match current {
                        None => self.tr("继承全局", "Inherit").to_string(),
                        Some(e) => if is_zh { e.label_zh() } else { e.label_en() }.to_string(),
                    };
                    Button::new("proj-override-effort")
                        .ghost()
                        .small()
                        .child(lbl)
                        .dropdown_menu(move |mut menu, _, _| {
                            let app_inherit = app.clone();
                            menu = menu.item(
                                PopupMenuItem::new(if is_zh { "继承全局" } else { "Inherit" })
                                    .checked(current.is_none())
                                    .on_click(move |_, _, cx| {
                                        let _ = app_inherit.update(cx, |this, cx| {
                                            this.project_overrides.reasoning_effort = None;
                                            this.persist_active_session();
                                            cx.notify();
                                        });
                                    }),
                            );
                            for effort in cnx_runtime::ReasoningEffort::ALL {
                                let app = app.clone();
                                let elbl = if is_zh { effort.label_zh() } else { effort.label_en() };
                                menu = menu.item(
                                    PopupMenuItem::new(elbl)
                                        .checked(current == Some(effort))
                                        .on_click(move |_, _, cx| {
                                            let _ = app.update(cx, |this, cx| {
                                                this.project_overrides.reasoning_effort = Some(effort);
                                                this.persist_active_session();
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        })
                        .into_any_element()
                },
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("项目默认沙箱模式", "Project sandbox mode"),
                self.tr("覆写当前项目的 OS 沙箱级别。", "Override sandbox mode for this project."),
                {
                    let app = cx.entity().downgrade();
                    let is_zh = self.language == Language::Chinese;
                    let current = self.project_overrides.sandbox_mode;
                    let lbl = match current {
                        None => self.tr("继承全局", "Inherit").to_string(),
                        Some(m) => if is_zh { m.label_zh() } else { m.label_en() }.to_string(),
                    };
                    Button::new("proj-override-sandbox")
                        .ghost()
                        .small()
                        .child(lbl)
                        .dropdown_menu(move |mut menu, _, _| {
                            let app_inherit = app.clone();
                            menu = menu.item(
                                PopupMenuItem::new(if is_zh { "继承全局" } else { "Inherit" })
                                    .checked(current.is_none())
                                    .on_click(move |_, _, cx| {
                                        let _ = app_inherit.update(cx, |this, cx| {
                                            this.project_overrides.sandbox_mode = None;
                                            this.persist_active_session();
                                            cx.notify();
                                        });
                                    }),
                            );
                            for mode in cnx_runtime::SandboxMode::ALL {
                                let app = app.clone();
                                let mlbl = if is_zh { mode.label_zh() } else { mode.label_en() };
                                menu = menu.item(
                                    PopupMenuItem::new(mlbl)
                                        .checked(current == Some(mode))
                                        .on_click(move |_, _, cx| {
                                            let _ = app.update(cx, |this, cx| {
                                                this.project_overrides.sandbox_mode = Some(mode);
                                                this.persist_active_session();
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        })
                        .into_any_element()
                },
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("项目专属模型", "Project pinned model"),
                self.tr("覆写当前项目的默认模型 Key/ID。", "Override model key/ID for this project."),
                {
                    let app = cx.entity().downgrade();
                    let is_zh = self.language == Language::Chinese;
                    let current = self.project_overrides.model.clone();
                    let enabled = self.provider_ui.provider_registry.enabled_models();
                    let models: Vec<(String, String)> = enabled
                        .into_iter()
                        .map(|m| (m.key.clone(), m.display_name.clone()))
                        .collect();
                    let lbl = current
                        .clone()
                        .unwrap_or_else(|| self.tr("继承全局", "Inherit").to_string());
                    Button::new("proj-override-model")
                        .ghost()
                        .small()
                        .child(lbl)
                        .dropdown_menu(move |mut menu, _, _| {
                            let app_inherit = app.clone();
                            menu = menu.item(
                                PopupMenuItem::new(if is_zh { "继承全局" } else { "Inherit" })
                                    .checked(current.is_none())
                                    .on_click(move |_, _, cx| {
                                        let _ = app_inherit.update(cx, |this, cx| {
                                            this.project_overrides.model = None;
                                            this.persist_active_session();
                                            cx.notify();
                                        });
                                    }),
                            );
                            for (key, display) in &models {
                                let k = key.clone();
                                let app = app.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(display.clone())
                                        .checked(current.as_deref() == Some(k.as_str()))
                                        .on_click(move |_, _, cx| {
                                            let k = k.clone();
                                            let _ = app.update(cx, |this, cx| {
                                                this.project_overrides.model = Some(k);
                                                this.persist_active_session();
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        })
                        .into_any_element()
                },
                false,
                c,
            ));
        let primary = cx.theme().primary;
        let small_text = self.ui_text(12.);
        let cur_personality = self.preferences.personality;
        let personality_row = div()
            .v_flex()
            .w_full()
            .gap(px(8.))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(
                        [
                            (
                                cnx_runtime::AgentPersonality::Pragmatic,
                                "pers-pragmatic",
                                self.tr("务实", "Pragmatic"),
                            ),
                            (
                                cnx_runtime::AgentPersonality::Friendly,
                                "pers-friendly",
                                self.tr("友好", "Friendly"),
                            ),
                            (
                                cnx_runtime::AgentPersonality::Concise,
                                "pers-concise",
                                self.tr("极简", "Concise"),
                            ),
                            (
                                cnx_runtime::AgentPersonality::Detailed,
                                "pers-detailed",
                                self.tr("详尽", "Detailed"),
                            ),
                            (
                                cnx_runtime::AgentPersonality::None,
                                "pers-none",
                                self.tr("默认无预设", "None"),
                            ),
                        ]
                        .into_iter()
                        .map(|(p, id, lbl)| {
                            chip_button(id, cur_personality == p, lbl, small_text, primary, c)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_personality(p, cx);
                                }))
                        }),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.settings_field(&self.codex_eco.personality_note_input, c)),
                    )
                    .child(
                        Button::new("personality-note-save")
                            .outline()
                            .small()
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .child(self.tr("保存补充风格", "Save Note"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_personality_note(cx);
                            })),
                    ),
            )
            .into_any_element();
        let cur_quota = self.preferences.max_managed_worktrees.clamp(5, 30);
        let quota_row = div()
            .h_flex()
            .items_center()
            .gap(px(6.))
            .children([10usize, 15, 25].into_iter().map(|q| {
                chip_button(
                    format!("wt-quota-{q}"),
                    cur_quota == q,
                    format!("{q}"),
                    small_text,
                    primary,
                    c,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.preferences.max_managed_worktrees = q;
                    this.persist_active_session();
                    cx.notify();
                }))
            }))
            .into_any_element();
        let personality_and_worktree_card = card(c)
            .child(setting_row(
                self.tr("回复风格 (Personality)", "Agent personality"),
                self.tr(
                    "统一设置 Codex 的沟通密度与自定义补充偏好（自动同步 ~/.codex/config.toml）。",
                    "Unified Codex communication style and custom personality note.",
                ),
                personality_row,
                true,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(setting_row(
                self.tr("托管工作树上限", "Managed worktree quota"),
                self.tr(
                    "超出配额的最旧干净工作树将自动生成 .patch 快照归档后回收（官方默认 15 个）。",
                    "Oldest idle worktrees beyond quota are archived as .patch snapshots before eviction (default 15).",
                ),
                quota_row,
                false,
                c,
            ));
        let runtime_engine_card = self.general_runtime_engine_card(c, cx);
        let search_active = !self
            .settings_ui
            .settings_search_input
            .read(cx)
            .value()
            .trim()
            .is_empty();
        let cat = if search_active {
            0
        } else {
            self.settings_ui.general_category_filter
        };
        let show_core = matches!(cat, 0 | 1);
        let show_sandbox = matches!(cat, 0 | 2);
        let show_permissions = matches!(cat, 0 | 3);
        let show_overrides = matches!(cat, 0 | 4);
        let cat_pills: [(u8, &str, &str); 5] = [
            (0, "全部", "All"),
            (1, "核心与界面", "Core & UI"),
            (2, "执行沙箱", "Sandbox"),
            (3, "系统权限", "Permissions"),
            (4, "当前项目覆写", "Project Overrides"),
        ];
        let category_bar = div()
            .id("general-settings-category-nav")
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(cat_pills.into_iter().map(|(code, zh, en)| {
                chip_button(
                    format!("general-cat-pill-{code}"),
                    cat == code,
                    self.tr(zh, en),
                    small_text,
                    primary,
                    c,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings_ui.general_category_filter = code;
                    cx.notify();
                }))
            }));

        div()
            .v_flex()
            .gap(px(16.))
            .when(!search_active, |col| col.child(category_bar))
            .when_some(
                runtime_engine_card.filter(|_| show_core),
                |col, engine_card| col.child(engine_card),
            )
            .when(show_core, |col| {
                col.child(general_card)
                    .child(personality_and_worktree_card)
                    .child(self.data_storage_card(c, cx))
            })
            .when(show_sandbox, |col| col.child(security_card))
            .when(show_permissions, |col| {
                col.child(self.permissions_settings_card(c, cx))
            })
            .when(show_overrides, |col| col.child(overrides_card))
            .into_any_element()
    }

    fn data_storage_row(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        desc: String,
        path: Option<PathBuf>,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(path) = path else {
            return setting_row(
                label,
                desc,
                div()
                    .text_size(self.ui_text(12.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr("未检测到", "Not found"))
                    .into_any_element(),
                false,
                c,
            )
            .into_any_element();
        };
        let path_text = path.display().to_string();
        let btn_path = path;
        setting_row(
            label,
            format!("{desc}\n{path_text}"),
            SettingsCommand::new(
                id,
                settings_secondary_button(
                    id,
                    self.tr("打开目录", "Open Folder"),
                    Glyph::Folder,
                    self.ui_text(14.),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    match crate::open_external::reveal_path_in_file_manager(&btn_path) {
                        Ok(()) => {
                            this.settings_ui.settings_error.clear();
                        }
                        Err(err) => {
                            this.settings_ui.settings_error = err.to_string();
                            this.push_toast(
                                crate::toast_stack::ToastKind::Error,
                                this.tr("无法打开目录", "Cannot open folder").to_string(),
                                Some(err.to_string()),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                })),
                CommandKind::Neutral,
                c,
                self.preferences.reduced_motion,
            )
            .into_any_element(),
            false,
            c,
        )
        .into_any_element()
    }

    fn data_storage_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let data_dir = cnx_runtime::default_managed_data_dir();
        let kernel_dir =
            cnx_protocol::paths::user_home_dir().map(|home| home.join(".codex-native"));
        let memory_path = cnx_runtime::default_memory_store_path();
        let whisper_dir = cnx_runtime::voice_models::default_whisper_models_dir();
        let workspace = self.active_workspace_dir();
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.to_path_buf()));
        card(c)
            .child(setting_row(
                self.tr("数据与存储", "Data & Storage"),
                if is_zh {
                    "以下为应用实际使用的数据目录。会话记录以明文 JSON 保存在本地磁盘（未做静态加密），请勿在共享电脑或同步网盘存放敏感会话内容。"
                } else {
                    "Actual data locations used by the app. Session records are stored locally as plaintext JSON (not encrypted at rest); avoid storing sensitive sessions on shared PCs or synced folders."
                },
                div()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(rgba(c.card_user_bg))
                    .text_size(self.ui_text(11.5))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr("本地明文存储", "Local plaintext"))
                    .into_any_element(),
                false,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(self.data_storage_row(
                "open-managed-data-dir",
                self.tr("会话/日志/账本目录", "Sessions / logs / ledger"),
                self.tr(
                    "会话 JSON、codex-native.log、记忆与用量账本。",
                    "Session JSON, codex-native.log, memories, and usage ledger.",
                )
                .to_string(),
                data_dir,
                c,
                cx,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(self.data_storage_row(
                "open-kernel-dir",
                self.tr("内置内核与模型目录", "Kernel & models"),
                self.tr(
                    "codex-harness 内核组件与 Whisper 模型文件。",
                    "codex-harness binaries and Whisper models.",
                )
                .to_string(),
                kernel_dir,
                c,
                cx,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(self.data_storage_row(
                "open-memory-store",
                self.tr("本地记忆存储", "Local memories"),
                self.tr("跨会话记忆 JSON 与导出源。", "Cross-session memory JSON store.")
                    .to_string(),
                Some(memory_path),
                c,
                cx,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(self.data_storage_row(
                "open-whisper-models-dir",
                self.tr("Whisper 模型目录", "Whisper models"),
                self.tr("下载的 GGML 语音识别模型。", "Downloaded GGML speech models.")
                    .to_string(),
                Some(whisper_dir),
                c,
                cx,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(self.data_storage_row(
                "open-workspace-dir",
                self.tr("当前工作区", "Current workspace"),
                self.tr(
                    "项目文件与 .codex/MEMORY.md 导出位置。",
                    "Project files and .codex/MEMORY.md export target.",
                )
                .to_string(),
                Some(workspace),
                c,
                cx,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(self.data_storage_row(
                "open-install-dir",
                self.tr("安装目录", "Install directory"),
                self.tr(
                    "主程序与随包组件所在位置。",
                    "Main binary and bundled companions.",
                )
                .to_string(),
                install_dir,
                c,
                cx,
            ))
            .into_any_element()
    }

    fn general_runtime_engine_card(
        &self,
        c: &ThemeColors,
        #[cfg_attr(not(feature = "codex-harness"), allow(unused_variables))] cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !engine_switch_available() {
            return None;
        }
        #[cfg(feature = "codex-harness")]
        let small_size = self.ui_text(12.);
        #[cfg(feature = "codex-harness")]
        let is_zh = self.language == Language::Chinese;

        let panel = card(c).child(setting_row(
            self.tr("运行引擎 (Codex / Pi)", "Agent engine (Codex / Pi)"),
            self.tr(
                "Codex 双擎主备模式优先连接官方 App-Server，未安装或使用第三方兼容模型时自动回退内置内核；Pi 自由模式全程使用纯内置原生内核。",
                "Codex Dual-Engine prefers official App-Server with automatic built-in fallback for 3rd-party gateways; Pi Native runs 100% in-process.",
            ),
            SettingsSelect::new(
                "settings-engine",
                settings_select(
                    Select::new(&self.settings_ui.settings_engine),
                    self.ui_text(14.),
                    c,
                )
                .w_full()
                .focus_ring(false)
                .accessibility_label(self.tr("运行引擎", "Agent engine")),
                c,
                self.preferences.reduced_motion,
            )
            .w(px(236.))
            .into_any_element(),
            false,
            c,
        ));

        #[cfg(feature = "codex-harness")]
        let panel = {
            let status = &self.native_ui.codex_engine_status;
            let installing = self.native_ui.codex_engine_installing;
            let status_summary = status.summary_label(is_zh);
            let path_hint = status
                .binary_path
                .as_ref()
                .map(|p| format!(" · {}", p.display()))
                .unwrap_or_default();
            let is_managed = status.source == Some(cnx_runtime::CodexBinarySource::ManagedStore);
            let is_bundled_harness =
                status.source == Some(cnx_runtime::CodexBinarySource::BundledHarness);
            panel
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(
                    div()
                        .px(px(16.))
                        .py(px(12.))
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(220.))
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .font_medium()
                                        .child(self.tr("Codex 内核组件", "Codex Kernel Component")),
                                )
                                .child(
                                    div()
                                        .text_size(small_size)
                                        .text_color(rgba(c.muted_foreground))
                                        .child(format!("{status_summary}{path_hint}")),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    Button::new("general-codex-redetect")
                                        .ghost()
                                        .small()
                                        .disabled(installing || self.native_ui.codex_engine_probing)
                                        .child(if self.native_ui.codex_engine_probing {
                                            self.tr("正在探测…", "Probing…")
                                        } else {
                                            self.tr("重新探测", "Re-detect")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.redetect_codex_engine_action(cx);
                                        })),
                                )
                                .when(!is_bundled_harness, |row| {
                                    row.child(
                                        Button::new("general-codex-install")
                                            .secondary()
                                            .small()
                                            .disabled(installing)
                                            .child(if installing {
                                                self.tr("下载安装中…", "Installing…")
                                            } else if status.installed {
                                                self.tr("更新托管内核", "Update Kernel")
                                            } else {
                                                self.tr("一键安装内核", "Install Kernel")
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.install_codex_engine_action(cx);
                                            })),
                                    )
                                })
                                .when(is_managed, |row| {
                                    row.child(
                                        Button::new("general-codex-uninstall")
                                            .ghost()
                                            .small()
                                            .disabled(installing)
                                            .child(self.tr("移除托管版", "Uninstall Managed"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.uninstall_codex_engine_action(cx);
                                            })),
                                    )
                                }),
                        ),
                )
        };

        Some(panel.into_any_element())
    }

    pub(super) fn advanced_and_sync_settings(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_size = self.ui_text(12.);
        let is_zh = self.language == Language::Chinese;

        let proxy_active = !self.preferences.proxy.is_empty();
        let sync_active = self.preferences.gist_sync.enabled;
        let bundle_count = self.agentconfig.agentconfig_configurations.len();
        let sync_expanded = self.agentconfig.agentconfig_pending_preview.is_some()
            || self
                .settings_ui
                .settings_expanded_cards
                .contains("advanced-sync");
        let remote_active = self.preferences.remote_control.enabled
            || self.effective_direct_remote().enabled
            || self
                .preferences
                .installed_plugins
                .iter()
                .any(|p| p.id == cnx_runtime::REMOTE_SANDBOX_PLUGIN_ID && p.enabled);
        let docs_pins_count =
            self.sync_remote.cached_docs.len() + self.project_overrides.pinned_files.len();
        let tts_active = self.preferences.tts_on_completion;
        let has_update = self
            .sync_remote
            .update_info
            .as_ref()
            .is_some_and(|i| i.has_update);
        let current_ver = env!("CARGO_PKG_VERSION");

        div()
            .v_flex()
            .gap(px(16.))
            .child(
                div()
                    .text_size(small_size)
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "低频系统配置、云端同步与远程环境已折叠收纳，点击任意卡片展开修改。",
                        "Infrequent network, sync, remote, and system tools are collapsed below. Click any card to configure.",
                    )),
            )
            .child(self.managed_deployment_card(c, cx))
            .child(collapsible_card(
                "advanced-proxy",
                self.tr("网络与 GitHub 代理", "Network & GitHub Proxy"),
                self.tr(
                    "HTTP/HTTPS/SOCKS5 代理、GitHub 克隆加速与 API 反代。",
                    "HTTP/SOCKS5 proxy, gh-proxy clone mirror & GitHub API proxy.",
                ),
                Some((
                    if proxy_active {
                        self.tr("已生效", "Active").into()
                    } else {
                        self.tr("未配置", "Off").into()
                    },
                    proxy_active,
                )),
                self.settings_ui.settings_expanded_cards.contains("advanced-proxy"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-proxy", cx)),
                || self.proxy_settings_card(c, cx),
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-sync",
                self.tr("配置包与云同步", "Config Bundles & Cloud Sync"),
                self.tr(
                    "GitHub Gist 跨设备加密同步，以及配置包导入、分享与备份。",
                    "Encrypted GitHub Gist session sync, plus config bundle import, sharing & backup.",
                ),
                Some((
                    if sync_active {
                        self.tr("Gist 同步已开", "Gist Sync On").into()
                    } else if bundle_count > 0 {
                        if is_zh {
                            format!("{bundle_count} 个配置源").into()
                        } else {
                            format!("{bundle_count} bundles").into()
                        }
                    } else {
                        self.tr("未启用", "Off").into()
                    },
                    sync_active || bundle_count > 0,
                )),
                sync_expanded,
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-sync", cx)),
                || {
                    div()
                        .v_flex()
                        .gap(px(16.))
                        .child(self.gist_sync_settings_card(c, cx))
                        .child(self.agentconfig_settings(c, cx))
                        .into_any_element()
                },
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-remote",
                self.tr(
                    "手机远程控制与远程执行环境 (Mobile PWA / SSH / 沙箱)",
                    "Mobile Remote Control & Remote Execution (PWA / SSH / Sandbox)",
                ),
                self.tr(
                    "扫码配对手机端审批控制台、SSH ControlMaster 全工具直连与自托管远程沙箱。",
                    "QR-paired Mobile PWA approval console, SSH ControlMaster bridge & remote sandbox.",
                ),
                Some((
                    if remote_active {
                        self.tr("已启用", "Active").into()
                    } else {
                        self.tr("本地模式", "Local").into()
                    },
                    remote_active,
                )),
                self.settings_ui.settings_expanded_cards.contains("advanced-remote"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-remote", cx)),
                || {
                    div()
                        .v_flex()
                        .gap(px(16.))
                        .child(self.mobile_remote_control_card(c, cx))
                        .child(self.im_bot_gateway_card(c, cx))
                        .child(self.direct_remote_bridge_card(c, cx))
                        .child(self.optional_plugins_and_remote_sandbox_card(c, cx))
                        .into_any_element()
                },
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-browser-docs",
                self.tr("浏览器会话桥接与文档缓存", "Browser Bridge & Local Docs"),
                self.tr(
                    "Chrome CDP 已登录状态复用、@docs 技术文档抓取与工作区固定文件。",
                    "Chrome CDP session bridge, local @docs cache & pinned workspace context files.",
                ),
                (docs_pins_count > 0).then(|| {
                    (
                        if is_zh {
                            format!("{docs_pins_count} 项已缓存")
                        } else {
                            format!("{docs_pins_count} items")
                        }
                        .into(),
                        true,
                    )
                }),
                self.settings_ui.settings_expanded_cards.contains("advanced-browser-docs"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-browser-docs", cx)),
                || {
                    div()
                        .v_flex()
                        .gap(px(16.))
                        .child(self.chrome_cdp_bridge_card(c, cx))
                        .child(self.doc_cache_and_pins_card(c, cx))
                        .into_any_element()
                },
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-voice",
                self.tr("语音输入与完成播报", "Voice Input & TTS"),
                self.tr(
                    "本地 Whisper 离线语音识别模型与任务完成语音播报。",
                    "Local Whisper GGML speech-to-text models and OS completion TTS.",
                ),
                Some((
                    if tts_active {
                        self.tr("播报已开", "TTS On").into()
                    } else {
                        self.tr("按需使用", "Manual").into()
                    },
                    tts_active,
                )),
                self.settings_ui.settings_expanded_cards.contains("advanced-voice"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-voice", cx)),
                || self.voice_and_tts_card(c, cx),
                font_size,
                small_size,
                c,
            ))
            .child(collapsible_card(
                "advanced-system",
                self.tr("多仓库协同、更新与运行引擎", "Multi-Root, App Updates & Engine"),
                self.tr(
                    "关联多个 Git 仓库、检查新版本以及切换底层运行时引擎。",
                    "Link multiple Git repositories, check app updates & switch agent engine.",
                ),
                Some((
                    if has_update {
                        self.tr("有新版本", "Update available").into()
                    } else {
                        format!("v{current_ver}").into()
                    },
                    has_update,
                )),
                self.settings_ui.settings_expanded_cards.contains("advanced-system"),
                cx.listener(|this, _, _, cx| this.toggle_settings_card("advanced-system", cx)),
                || {
                    div()
                        .v_flex()
                        .gap(px(16.))
                        .when(engine_switch_available(), |col| {
                            let active_engine = self.session.engine;
                            let primary = cx.theme().primary;
                            col.child(card(c).child(setting_row(
                                self.tr("运行引擎", "Agent engine"),
                                self.tr(
                                    "双擎主备模式优先连接官方 codex app-server 子进程，未安装或切至第三方模型时自动回退内置 cnx-runtime；Pi 自由模式全程使用纯内置单进程内核。",
                                    "Dual-engine mode prefers official codex app-server and auto-falls back to built-in cnx-runtime when uninstalled or using 3rd-party models; Pi Native runs 100% in-process.",
                                ),
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .child(
                                        chip_button(
                                            "adv-engine-codex",
                                            active_engine == cnx_runtime::EngineKind::CodexCompatible,
                                            self.tr("Codex 双擎主备", "Codex Dual-Engine"),
                                            small_size,
                                            primary,
                                            c,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_engine_mode(
                                                cnx_runtime::EngineKind::CodexCompatible,
                                                window,
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        chip_button(
                                            "adv-engine-pi",
                                            active_engine == cnx_runtime::EngineKind::PiNative,
                                            self.tr("Pi 自由模式（纯内置内核）", "Pi Native"),
                                            small_size,
                                            primary,
                                            c,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_engine_mode(
                                                cnx_runtime::EngineKind::PiNative,
                                                window,
                                                cx,
                                            );
                                        })),
                                    )
                                    .into_any_element(),
                                false,
                                c,
                            )))
                        })
                        .children({
                            #[cfg(feature = "codex-harness")]
                            {
                                let status = &self.native_ui.codex_engine_status;
                                let installing = self.native_ui.codex_engine_installing;
                                let status_summary = status.summary_label(is_zh);
                                let path_hint = status
                                    .binary_path
                                    .as_ref()
                                    .map(|p| format!(" · {}", p.display()))
                                    .unwrap_or_default();
                                let is_managed = status.source
                                    == Some(cnx_runtime::CodexBinarySource::ManagedStore);
                                let is_bundled_harness = status.source
                                    == Some(cnx_runtime::CodexBinarySource::BundledHarness);
                                Some(
                                    card(c)
                                        .child(
                                            div()
                                                .px(px(16.))
                                                .py(px(12.))
                                                .h_flex()
                                                .flex_wrap()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(12.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w(px(220.))
                                                        .v_flex()
                                                        .gap(px(4.))
                                                        .child(
                                                            div()
                                                                .font_medium()
                                                                .child(self.tr(
                                                                    "Codex 内核组件",
                                                                    "Codex Kernel Component",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(small_size)
                                                                .text_color(rgba(
                                                                    c.muted_foreground,
                                                                ))
                                                                .child(format!(
                                                                    "{status_summary}{path_hint}"
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap(px(8.))
                                                        .child(
                                                            Button::new("settings-codex-redetect")
                                                                .ghost()
                                                                .small()
                                                                .disabled(installing || self.native_ui.codex_engine_probing)
                                                                .child(if self.native_ui.codex_engine_probing {
                                                                    self.tr("正在探测…", "Probing…")
                                                                } else {
                                                                    self.tr("重新探测", "Re-detect")
                                                                })
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.redetect_codex_engine_action(cx);
                                                                    },
                                                                )),
                                                        )
                                                        .when(!is_bundled_harness, |row| {
                                                            row.child(
                                                                Button::new("settings-codex-install")
                                                                    .primary()
                                                                    .small()
                                                                    .disabled(installing)
                                                                    .child(if installing {
                                                                        self.tr(
                                                                            "下载安装中…",
                                                                            "Installing…",
                                                                        )
                                                                    } else if status.installed {
                                                                        self.tr(
                                                                            "更新托管内核 (gh-proxy)",
                                                                            "Update Managed (gh-proxy)",
                                                                        )
                                                                    } else {
                                                                        self.tr(
                                                                            "一键安装内核 (gh-proxy)",
                                                                            "Install Kernel (gh-proxy)",
                                                                        )
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.install_codex_engine_action(cx);
                                                                        },
                                                                    )),
                                                            )
                                                        })
                                                        .when(is_managed, |row| {
                                                            row.child(
                                                                Button::new(
                                                                    "settings-codex-uninstall",
                                                                )
                                                                .secondary()
                                                                .small()
                                                                .disabled(installing)
                                                                .child(self.tr(
                                                                    "移除托管版",
                                                                    "Uninstall Managed",
                                                                ))
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.uninstall_codex_engine_action(cx);
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element(),
                                )
                            }
                            #[cfg(not(feature = "codex-harness"))]
                            {
                                Option::<AnyElement>::None
                            }
                        })
                        .child(self.app_updates_card(c, cx))
                        .child(self.multi_root_workspaces_card(c, cx))
                        .into_any_element()
                },
                font_size,
                small_size,
                c,
            ))
            .into_any_element()
    }

    fn multi_root_workspaces_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.sync_remote.multi_root_busy;
        let extra = self.project_overrides.additional_workspaces.clone();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "多仓库协同工作区 (Multi-Root)",
                                        "Coordinated Multi-Root Workspaces",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "为当前工作区关联多个本地 Git 仓库，自动注入分支状态至 Agent 上下文并支持右侧一键批量提交。",
                                        "Link extra local Git repositories to inject branch/dirty status into Agent context and batch-commit.",
                                    )),
                            ),
                    )
                    .child(
                        Button::new("mr-settings-refresh")
                            .secondary()
                            .small()
                            .disabled(busy)
                            .child(self.tr("刷新状态", "Refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_multi_root_statuses(cx);
                            })),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .when_some(self.sync_remote.inputs.as_ref(), |row, sr_inputs| {
                                row.child(div().flex_1().child(self.settings_field(&sr_inputs.extra_repo_input, c)))
                            })
                            .child(
                                Button::new("mr-add-btn")
                                    .primary()
                                    .small()
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .child(self.tr("添加关联仓库", "Link Repo"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_additional_workspace_from_input(window, cx);
                                    })),
                            ),
                    )
                    .children(extra.into_iter().map(|path| {
                        let status = self
                            .sync_remote.multi_root_statuses
                            .iter()
                            .find(|s| s.root.to_string_lossy() == path.as_str());
                        let subtitle = match status {
                            Some(st) => format!(
                                "{} · [{}] · {} changed",
                                st.name,
                                st.branch,
                                st.changed_files.len()
                            ),
                            None => path.clone(),
                        };
                        let rm_path = path.clone();
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(subtitle),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(path),
                                    ),
                            )
                            .child(
                                Button::new(format!("mr-rm-{rm_path}"))
                                    .ghost()
                                    .small()
                                    .child(self.tr("移除", "Remove"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_additional_workspace(&rm_path, cx);
                                    })),
                            )
                    }))
                    .when(!self.sync_remote.multi_root_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.sync_remote.multi_root_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn app_updates_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let current_ver = env!("CARGO_PKG_VERSION");
        let checking = self.sync_remote.update_checking;
        let downloading = self.sync_remote.update_downloading;
        let auto_check = self.preferences.auto_check_updates;
        let has_update = self
            .sync_remote
            .update_info
            .as_ref()
            .is_some_and(|i| i.has_update);
        let release_url = self
            .sync_remote
            .update_info
            .as_ref()
            .map(|i| i.release_url.clone())
            .unwrap_or_default();
        let asset_name = self
            .sync_remote
            .update_info
            .as_ref()
            .and_then(|i| i.matched_asset.as_ref().map(|a| a.name.clone()));

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(format!(
                                        "{} (v{current_ver})",
                                        self.tr("应用更新 (GitHub Releases)", "App Updates (GitHub Releases)")
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "通过 GitHub Releases API 检查新版本并自动匹配当前平台安装包（经由代理/gh-proxy 加速下载 + SHA-256 校验）。",
                                        "Check GitHub Releases API and download platform installer via Proxy/gh-proxy with SHA-256 check.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("空闲时自动更新", "Update when idle")),
                                    )
                                    .child(SettingsSwitch::new(
                                        "update-idle-toggle",
                                        self.preferences.update_app_when_idle,
                                        self.preferences.reduced_motion,
                                        self.tr("空闲时自动安装更新", "Update app when idle").into(),
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_update_app_when_idle(cx);
                                        }),
                                    )),
                            )
                            .child(SettingsSwitch::new(
                                "update-auto-toggle",
                                auto_check,
                                self.preferences.reduced_motion,
                                self.tr("自动检查更新", "Auto check updates").into(),
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_auto_check_updates(cx);
                                }),
                            )),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("update-repo-toggle")
                                    .ghost()
                                    .small()
                                    .child(if self.settings_ui.update_repo_editor_open {
                                        self.tr("收起发布仓库 ▾", "Hide Custom Repo ▾")
                                    } else {
                                        self.tr("自定义发布仓库 ▸", "Custom Repo ▸")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_ui.update_repo_editor_open = !this.settings_ui.update_repo_editor_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("update-check-btn")
                                    .primary()
                                    .small()
                                    .disabled(checking)
                                    .child(self.tr("立即检查更新", "Check Updates"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.check_for_updates_now(cx);
                                    })),
                            ),
                    )
                    .when(self.settings_ui.update_repo_editor_open, |col| {
                        let Some(sr_inputs) = self.sync_remote.inputs.as_ref() else {
                            return col;
                        };
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .items_end()
                                .child(
                                    div().flex_1().child(labeled_input(
                                        self.tr("GitHub 发布仓库 (owner/repo)", "GitHub Release Repo (owner/repo)"),
                                        &sr_inputs.update_repo_input,
                                        self.ui_text(14.),
                                        self.ui_text(12.),
                                        c,
                                        self.preferences.reduced_motion,
                                    )),
                                )
                                .child(
                                    Button::new("update-save-repo-btn")
                                        .secondary()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("保存仓库", "Save Repo"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_update_repo(cx);
                                        })),
                                ),
                        )
                    })
                    .when(has_update, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .items_center()
                                .child(
                                    Button::new("update-download-btn")
                                        .primary()
                                        .small()
                                        .disabled(downloading)
                                        .child(match &asset_name {
                                            Some(name) => format!(
                                                "{} ({name})",
                                                self.tr("下载安装包", "Download")
                                            ),
                                            None => self.tr("前往发布页", "Open Release").into(),
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.download_available_update(cx);
                                        })),
                                )
                                .when(!release_url.is_empty(), |r| {
                                    let url_open = release_url.clone();
                                    r.child(
                                        Button::new("update-open-url")
                                            .ghost()
                                            .small()
                                            .child(self.tr("查看 Release Notes", "Release Notes"))
                                            .on_click(move |_, _, _| {
                                                let _ = crate::open_external::open_external_url(
                                                    &url_open,
                                                );
                                            }),
                                    )
                                }),
                        )
                    })
                    .when_some(self.sync_remote.update_downloaded_path.clone(), |col, _| {
                        col.child(
                            Button::new("update-open-installer")
                                .secondary()
                                .small()
                                .child(self.tr("打开已下载安装包", "Open Downloaded Installer"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_downloaded_update(cx);
                                })),
                        )
                    })
                    .when(!self.sync_remote.update_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.sync_remote.update_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn proxy_settings_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let configured = !self.preferences.proxy.is_empty();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr("网络与 GitHub 代理", "Network & GitHub Proxy")),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "统一注入 gh CLI、技能/插件 GitHub 克隆、API 反代与 Gist 同步连接。",
                                        "Applies HTTP/SOCKS5, gh-proxy clone mirror & GitHub API proxy to CLI, downloads & Gist sync.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .when(configured, |r| {
                                r.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .text_color(rgb(c.accent_green))
                                        .child(self.tr("已生效", "Active")),
                                )
                            })
                            .child(
                                Button::new("proxy-clear-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("清空", "Clear"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_proxy_settings(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .child(div().flex_1().child(labeled_input(
                                    "HTTP Proxy",
                                    &sr_inputs.proxy_http_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(div().flex_1().child(labeled_input(
                                    "HTTPS Proxy",
                                    &sr_inputs.proxy_https_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                ))),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .child(div().flex_1().child(labeled_input(
                                    "ALL / SOCKS5 Proxy",
                                    &sr_inputs.proxy_all_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(div().flex_1().child(labeled_input(
                                    self.tr("GitHub 克隆加速", "GitHub Clone Mirror"),
                                    &sr_inputs.proxy_gh_clone_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                ))),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .items_end()
                                .child(div().flex_1().child(labeled_input(
                                    self.tr("GitHub API 反代", "GitHub API Proxy"),
                                    &sr_inputs.proxy_gh_api_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(
                                    Button::new("proxy-probe-mirrors-btn")
                                        .secondary()
                                        .small()
                                        .h(px(32.))
                                        .disabled(self.sync_remote.proxy_probing)
                                        .child(if self.sync_remote.proxy_probing {
                                            self.tr("测速中...", "Probing...")
                                        } else {
                                            self.tr("测速并选用最快镜像", "Probe Fastest Mirror")
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.probe_and_select_fastest_github_mirror(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("proxy-save-btn")
                                        .primary()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("保存代理配置", "Save Proxy"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_proxy_settings(cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .pt(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .v_flex()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(self.ui_text(13.))
                                                .text_color(rgb(c.text_primary))
                                                .child(self.tr(
                                                    "自动启用内置 gh-proxy / HuggingFace 镜像回退",
                                                    "Auto-fallback to built-in gh-proxy & HuggingFace mirrors",
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(self.tr(
                                                    "直连失败时自动尝试 gh-proxy.com / ghfast.top / ghproxy.net 与 hf-mirror.com，并记忆最快节点。",
                                                    "Falls back to gh-proxy.com / ghfast.top / ghproxy.net and hf-mirror.com on direct failure.",
                                                )),
                                        ),
                                )
                                .child(SettingsSwitch::new(
                                    "proxy-builtin-mirrors-toggle",
                                    self.preferences.proxy.enable_builtin_gh_mirrors,
                                    self.preferences.reduced_motion,
                                    self.tr("内置镜像回退", "Built-in mirror fallback").into(),
                                    cx.listener(|this, _, _, cx| {
                                        this.toggle_builtin_gh_mirrors(cx);
                                    }),
                                )),
                        )
                    })
                    .when(!self.sync_remote.proxy_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.sync_remote.proxy_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn gist_sync_settings_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.preferences.gist_sync.enabled;
        let auto_sync = self.preferences.gist_sync.auto_sync;
        let busy = self.sync_remote.gist_sync_busy;
        let last_sync = self
            .preferences
            .gist_sync
            .last_synced_at
            .map(|ts| format!("Last sync: {ts}"))
            .unwrap_or_default();
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "GitHub Gist 跨设备加密同步",
                                        "Private GitHub Gist Session Sync",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "使用 PBKDF2 + AES-256-GCM 端到端加密后同步至自有私有 Gist（口令不上传 GitHub）。",
                                        "End-to-end encrypted (PBKDF2 + AES-256-GCM) session sync to your private GitHub Gist.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("自动", "Auto")),
                                    )
                                    .child(SettingsSwitch::new(
                                        "gist-auto-toggle",
                                        auto_sync,
                                        self.preferences.reduced_motion,
                                        self.tr("自动轮询同步", "Auto Gist sync").into(),
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_gist_auto_sync(cx);
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("启用", "Enable")),
                                    )
                                    .child(SettingsSwitch::new(
                                        "gist-enable-toggle",
                                        enabled,
                                        self.preferences.reduced_motion,
                                        self.tr("启用 Gist 同步", "Enable Gist sync").into(),
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_gist_sync_enabled(cx);
                                        }),
                                    )),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .child(div().flex_1().child(labeled_input(
                                    "Gist ID",
                                    &sr_inputs.gist_id_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(div().flex_1().child(labeled_input(
                                    self.tr("加密口令", "Encryption Passphrase"),
                                    &sr_inputs.gist_passphrase_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                ))),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .items_end()
                                .child(div().flex_1().child(labeled_input(
                                    "GitHub Token",
                                    &sr_inputs.gist_token_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(
                                    Button::new("gist-save-btn")
                                        .secondary()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("保存配置", "Save"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_gist_sync_settings(cx);
                                        })),
                                ),
                        )
                    })
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .child(
                                Button::new("gist-push-btn")
                                    .primary()
                                    .small()
                                    .h(px(32.))
                                    .disabled(busy)
                                    .child(self.tr("立即上传", "Push Now"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gist_sync_push_now(cx);
                                    })),
                            )
                            .child(
                                Button::new("gist-pull-btn")
                                    .secondary()
                                    .small()
                                    .h(px(32.))
                                    .disabled(busy)
                                    .child(self.tr("立即拉取", "Pull Now"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gist_sync_pull_now(cx);
                                    })),
                            ),
                    )
                    .when(!self.sync_remote.gist_sync_status.is_empty() || !last_sync.is_empty(), |col| {
                        let status_line = if !self.sync_remote.gist_sync_status.is_empty() {
                            self.sync_remote.gist_sync_status.clone()
                        } else {
                            last_sync
                        };
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(status_line),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn codex_import_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let busy = self.codex_import.codex_import_scanning
            || self.codex_import.codex_import_running
            || self.is_executing;
        let selected_count = self.codex_import.codex_import_selected_projects.len();
        let primary = cx.theme().primary;

        let toggle_chip = |id: &'static str, active: bool, label: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .h(px(26.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(if active {
                    primary
                } else {
                    rgba(c.settings_border).into()
                })
                .bg(if active {
                    rgba(c.selected)
                } else {
                    rgba(0x00000000)
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(small_text)
                        .text_color(rgb(c.text_primary))
                        .when(active, |row| {
                            row.child(Icon::new(Glyph::Check).size(px(12.)).flex_shrink_0())
                        })
                        .child(label),
                )
        };

        let mut panel = card(c)
            .p(px(16.))
            .gap(px(12.))
            .child(
                div()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(font_size)
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "从本机 Codex 导入项目与会话",
                                "Import projects & sessions from local Codex",
                            )),
                    )
                    .child(
                        settings_caption(
                            self.tr(
                                "导入采用本地托管拷贝，写入 Codex Native 自有目录；导入完成后可直接卸载 Codex Desktop 并清理 ~/.codex/ 而不丢数据。",
                                "Imports are copied into Codex Native's self-managed local storage; after migration you can safely uninstall Codex Desktop and delete ~/.codex/ without losing data.",
                            ),
                            font_size,
                            c,
                        )
                        .line_height(relative(1.5)),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        settings_secondary_button(
                            "codex-scan-default",
                            if self.codex_import.codex_import_scanning {
                                self.tr("扫描中...", "Scanning...")
                            } else {
                                self.tr("扫描 ~/.codex", "Scan ~/.codex")
                            },
                            Glyph::RefreshCw,
                            font_size,
                        )
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.scan_codex_home(None, window, cx);
                        })),
                    )
                    .child(
                        settings_secondary_button(
                            "codex-pick-dir",
                            self.tr("选择目录...", "Choose folder..."),
                            Glyph::Folder,
                            font_size,
                        )
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick_codex_home_dir(window, cx);
                        })),
                    ),
            );

        if let Some(ref discovery) = self.codex_import.codex_import_discovery {
            let include_archived = self.codex_import.codex_import_include_archived;
            let mut list = div()
                .id("codex-import-project-list")
                .v_flex()
                .w_full()
                .max_h(px(260.))
                .overflow_y_scroll()
                .on_scroll(|_, _, cx| {
                    cx.stop_propagation();
                })
                .gap(px(4.))
                .p(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(c.settings_border));

            if discovery.projects.is_empty() {
                list = list.child(
                    div()
                        .px(px(8.))
                        .py(px(10.))
                        .text_size(small_text)
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.tr(
                            "未发现任何 Codex 项目。",
                            "No Codex projects found in this directory.",
                        )),
                );
            } else {
                for (idx, project) in discovery.projects.iter().enumerate() {
                    let is_selected = self
                        .codex_import
                        .codex_import_selected_projects
                        .contains(&project.root_path);
                    let root_path = project.root_path.clone();
                    let count_label = if include_archived && project.archived_session_count > 0 {
                        match self.language {
                            Language::Chinese => format!(
                                "{} 活跃 · {} 归档",
                                project.active_session_count, project.archived_session_count
                            ),
                            Language::English => format!(
                                "{} active · {} archived",
                                project.active_session_count, project.archived_session_count
                            ),
                        }
                    } else {
                        match self.language {
                            Language::Chinese => format!("{} 条会话", project.active_session_count),
                            Language::English => {
                                format!("{} sessions", project.active_session_count)
                            }
                        }
                    };
                    let relocated_to = self
                        .codex_import
                        .codex_import_relocations
                        .get(&project.root_path)
                        .cloned();
                    let relocate_root = project.root_path.clone();
                    let status_badge = if let Some(ref target) = relocated_to {
                        Some((
                            match self.language {
                                Language::Chinese => format!("已重定位 → {}", target.display()),
                                Language::English => format!("Relocated → {}", target.display()),
                            },
                            rgb(c.accent_green),
                        ))
                    } else if !project.exists_on_disk {
                        Some((
                            self.tr("离线归档", "Offline archive").to_string(),
                            rgba(c.foreground_subtle),
                        ))
                    } else {
                        None
                    };

                    list = list.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Button::new(("codex-proj", idx))
                                    .ghost()
                                    .flex_1()
                                    .min_w_0()
                                    .h_auto()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_codex_import_project(root_path.clone(), cx);
                                    }))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .size(px(16.))
                                                    .flex_shrink_0()
                                                    .rounded(px(4.))
                                                    .border_1()
                                                    .border_color(if is_selected {
                                                        primary
                                                    } else {
                                                        rgba(c.settings_border).into()
                                                    })
                                                    .bg(if is_selected {
                                                        primary
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(is_selected, |box_el| {
                                                        box_el.child(
                                                            Icon::new(Glyph::Check)
                                                                .size(px(12.))
                                                                .text_color(rgb(0xffffff)),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .text_size(font_size)
                                                            .text_color(rgb(c.text_primary))
                                                            .truncate()
                                                            .child(project.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(small_text)
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .truncate()
                                                            .child(
                                                                project
                                                                    .root_path
                                                                    .display()
                                                                    .to_string(),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .when_some(status_badge, |row, (tag, color)| {
                                                        row.child(
                                                            div()
                                                                .max_w(px(180.))
                                                                .truncate()
                                                                .text_size(small_text)
                                                                .text_color(color)
                                                                .child(tag),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .text_size(small_text)
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(count_label),
                                                    ),
                                            ),
                                    ),
                            )
                            .when(!project.exists_on_disk, |row| {
                                row.child(
                                    settings_secondary_button(
                                        ("codex-proj-relocate", idx),
                                        self.tr("重新定位", "Relocate"),
                                        Glyph::Folder,
                                        small_text,
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.relocate_codex_import_project(
                                                relocate_root.clone(),
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                            }),
                    );
                }
            }

            let import_label = if self.codex_import.codex_import_running {
                self.tr("正在导入...", "Importing...")
            } else {
                self.tr("导入所选项目", "Import selected")
            };

            panel = panel
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    toggle_chip(
                                        "codex-toggle-archived",
                                        self.codex_import.codex_import_include_archived,
                                        self.tr("包含已归档会话", "Include archived"),
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.codex_import.codex_import_include_archived =
                                                !this.codex_import.codex_import_include_archived;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    toggle_chip(
                                        "codex-toggle-update",
                                        self.codex_import.codex_import_update_existing,
                                        self.tr("更新较新会话", "Update newer"),
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.codex_import.codex_import_update_existing =
                                                !this.codex_import.codex_import_update_existing;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    toggle_chip(
                                        "codex-toggle-exec",
                                        self.codex_import.codex_import_include_exec,
                                        self.tr("包含 codex exec 记录", "Include codex exec"),
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.codex_import.codex_import_include_exec =
                                                !this.codex_import.codex_import_include_exec;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    toggle_chip(
                                        "codex-toggle-full-migration",
                                        self.codex_import.codex_import_full_migration,
                                        self.tr(
                                            "完整独立迁移（插件/Rules/记忆/Skills/Prompts/环境）",
                                            "Full standalone migration (Plugins/Rules/Memories/Skills/Prompts/Env)",
                                        ),
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.codex_import.codex_import_full_migration =
                                                !this.codex_import.codex_import_full_migration;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    settings_secondary_button(
                                        "codex-select-all",
                                        self.tr("全选", "Select all"),
                                        Glyph::Check,
                                        small_text,
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.select_all_codex_import_projects(cx);
                                        },
                                    )),
                                )
                                .child(
                                    settings_secondary_button(
                                        "codex-select-clear",
                                        self.tr("清空", "Clear"),
                                        Glyph::X,
                                        small_text,
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.clear_codex_import_projects(cx);
                                        },
                                    )),
                                ),
                        ),
                )
                .child(list)
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Button::new("codex-import-confirm")
                                .primary()
                                .small()
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .disabled(busy || selected_count == 0)
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(font_size)
                                        .child(Icon::new(Glyph::Download).size(px(14.)))
                                        .child(format!("{import_label} ({selected_count})")),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.run_codex_bulk_import(window, cx);
                                })),
                        )
                        .child(
                            settings_secondary_button(
                                "codex-import-close",
                                self.tr("收起", "Close"),
                                Glyph::X,
                                font_size,
                            )
                            .disabled(self.codex_import.codex_import_running)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_codex_import_preview(cx);
                            })),
                        ),
                );
        }

        if !self.codex_import.codex_import_status.is_empty() {
            panel = panel.child(
                settings_caption(self.codex_import.codex_import_status.clone(), font_size, c)
                    .line_height(relative(1.5)),
            );
        }
        if !self.codex_import.codex_import_error.is_empty() {
            panel = panel.child(
                div()
                    .text_size(small_text)
                    .line_height(relative(1.5))
                    .text_color(cx.theme().danger)
                    .child(self.codex_import.codex_import_error.clone()),
            );
        }

        panel =
            panel.child(
                div()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.))
                    .bg(rgba(c.card_user_bg))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "会话 JSON 导入恢复与当前线程克隆",
                                        "Import Exported Session JSON & Clone Active Thread",
                                    )),
                            )
                            .child(
                                Button::new("clone-active-thread-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("克隆当前线程", "Clone Active Thread"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.duplicate_active_session_action(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().child(
                                self.settings_field(&self.aux_ui.session_import_path_input, c),
                            ))
                            .child(
                                Button::new("import-session-json-btn")
                                    .secondary()
                                    .small()
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .child(self.tr("导入 JSON", "Import JSON"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.import_session_json_from_path_action(window, cx);
                                    })),
                            ),
                    )
                    .when(!self.aux_ui.session_import_notice.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.muted_foreground))
                                .child(self.aux_ui.session_import_notice.clone()),
                        )
                    }),
            );

        panel = panel.child(
            div()
                .id("settings-wave12-workbench-card")
                .v_flex()
                .w_full()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .bg(rgba(c.card_user_bg))
                .child(
                    div()
                        .text_size(self.ui_text(13.))
                        .font_semibold()
                        .text_color(rgb(c.text_primary))
                        .child(self.tr(
                            "工作台双模式、独立回复语言与自治恢复策略",
                            "Workbench Mode, Reply Language & Autonomous Recovery",
                        )),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Button::new("settings-wb-mode-toggle")
                                .secondary()
                                .small()
                                .child(format!(
                                    "{}: {}",
                                    self.tr("模式", "Mode"),
                                    if self.language == Language::Chinese {
                                        self.preferences.workbench_mode.label_zh()
                                    } else {
                                        self.preferences.workbench_mode.label_en()
                                    }
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = match this.preferences.workbench_mode {
                                        cnx_runtime::WorkbenchMode::Coding => {
                                            cnx_runtime::WorkbenchMode::OfficeResearch
                                        }
                                        cnx_runtime::WorkbenchMode::OfficeResearch => {
                                            cnx_runtime::WorkbenchMode::Coding
                                        }
                                    };
                                    this.set_workbench_mode_action(next, cx);
                                })),
                        )
                        .child(
                            Button::new("settings-reply-lang-cycle")
                                .secondary()
                                .small()
                                .child(format!(
                                    "{}: {}",
                                    self.tr("回复语言", "Reply Lang"),
                                    if self.language == Language::Chinese {
                                        self.preferences.reply_language.label_zh()
                                    } else {
                                        self.preferences.reply_language.label_en()
                                    }
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = match this.preferences.reply_language {
                                        cnx_runtime::ReplyLanguage::FollowUi => {
                                            cnx_runtime::ReplyLanguage::Chinese
                                        }
                                        cnx_runtime::ReplyLanguage::Chinese => {
                                            cnx_runtime::ReplyLanguage::English
                                        }
                                        cnx_runtime::ReplyLanguage::English => {
                                            cnx_runtime::ReplyLanguage::Japanese
                                        }
                                        cnx_runtime::ReplyLanguage::Japanese => {
                                            cnx_runtime::ReplyLanguage::FollowUi
                                        }
                                    };
                                    this.set_reply_language_action(next, cx);
                                })),
                        )
                        .child(
                            Button::new("settings-model-prompt-profile-toggle")
                                .secondary()
                                .small()
                                .selected(self.preferences.model_prompt_profile_enabled)
                                .tooltip(self.tr(
                                    "按模型家族（DeepSeek / GLM / Kimi / Qwen / MiniMax）追加精简工具调用与事实核查约束",
                                    "Append concise model-family tool-calling guidance for DeepSeek / GLM / Kimi / Qwen / MiniMax",
                                ))
                                .child(format!(
                                    "{}: {}",
                                    self.tr("模型提示词适配", "Model Profile"),
                                    if self.preferences.model_prompt_profile_enabled {
                                        self.tr("开", "On")
                                    } else {
                                        self.tr("关", "Off")
                                    }
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.preferences.model_prompt_profile_enabled =
                                        !this.preferences.model_prompt_profile_enabled;
                                    this.persist_active_session();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("settings-approvals-reviewer-toggle")
                                .secondary()
                                .small()
                                .selected(
                                    self.preferences.approvals_reviewer
                                        == cnx_runtime::ApprovalsReviewerMode::AutoReview,
                                )
                                .child(format!(
                                    "{}: {}",
                                    self.tr("审批复核", "Reviewer"),
                                    if self.language == Language::Chinese {
                                        self.preferences.approvals_reviewer.label_zh()
                                    } else {
                                        self.preferences.approvals_reviewer.label_en()
                                    }
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = match this.preferences.approvals_reviewer {
                                        cnx_runtime::ApprovalsReviewerMode::User => {
                                            cnx_runtime::ApprovalsReviewerMode::AutoReview
                                        }
                                        cnx_runtime::ApprovalsReviewerMode::AutoReview => {
                                            cnx_runtime::ApprovalsReviewerMode::User
                                        }
                                    };
                                    this.set_session_approvals_reviewer_action(Some(next), cx);
                                })),
                        )
                        .child(
                            Button::new("settings-quota-auto-resume-toggle")
                                .ghost()
                                .small()
                                .selected(self.preferences.auto_resume_on_quota_reset)
                                .child(if self.preferences.auto_resume_on_quota_reset {
                                    self.tr("配额重置自动续跑：开", "Quota Auto-Resume: ON")
                                } else {
                                    self.tr("配额重置自动续跑：关", "Quota Auto-Resume: OFF")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.preferences.auto_resume_on_quota_reset =
                                        !this.preferences.auto_resume_on_quota_reset;
                                    this.persist_active_session();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("settings-install-updates-on-quit-toggle")
                                .ghost()
                                .small()
                                .selected(self.preferences.install_updates_on_quit)
                                .child(if self.preferences.install_updates_on_quit {
                                    self.tr("退出时安装更新：开", "Update on Quit: ON")
                                } else {
                                    self.tr("退出时安装更新：关", "Update on Quit: OFF")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.preferences.install_updates_on_quit =
                                        !this.preferences.install_updates_on_quit;
                                    this.persist_active_session();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("settings-clean-legacy-hidden-dirs-btn")
                                .ghost()
                                .small()
                                .tooltip(self.tr(
                                    "扫描并清理工作区遗留的历史隐藏临时目录（.dsh-acl-recovery / .ocr-pages）",
                                    "Remove legacy hidden temporary directories (.dsh-acl-recovery / .ocr-pages) from workspace root",
                                ))
                                .child(self.tr(
                                    "清理历史临时目录",
                                    "Clean Legacy Temp Dirs",
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let ws = this.active_workspace_dir();
                                    let cleaned = installer::clean_legacy_workspace_hidden_dirs(&ws);
                                    let msg = if cleaned.is_empty() {
                                        this.tr(
                                            "未发现遗留的历史临时目录（.dsh-acl-recovery / .ocr-pages）。",
                                            "No legacy hidden temporary directories (.dsh-acl-recovery / .ocr-pages) found.",
                                        )
                                        .to_string()
                                    } else if this.language == Language::Chinese {
                                        format!("已清理 {} 个历史临时目录：{}", cleaned.len(), cleaned.join(", "))
                                    } else {
                                        format!("Cleaned {} legacy directory(s): {}", cleaned.len(), cleaned.join(", "))
                                    };
                                    this.status_message = msg.clone();
                                    this.push_toast(
                                        crate::toast_stack::ToastKind::Success,
                                        this.tr("历史目录清理完成", "Legacy Cleanup Complete").to_string(),
                                        Some(msg),
                                        cx,
                                    );
                                    this.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("settings-bulk-cleanup-missing-projects-btn")
                                .ghost()
                                .small()
                                .child(self.tr(
                                    "批量清理失效项目与缓存",
                                    "Clean Missing Projects & Caches",
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let reg = desktop_state::ProjectRegistryStore::default_store()
                                        .load()
                                        .unwrap_or_default();
                                    let missing: Vec<PathBuf> = reg
                                        .entries
                                        .into_iter()
                                        .filter(|e| !e.path.exists())
                                        .map(|e| e.path)
                                        .collect();
                                    if let Ok(rep) = this.bulk_cleanup_projects_action(
                                        missing,
                                        desktop_state::BulkProjectCleanupOptions {
                                            remove_sessions: true,
                                            remove_managed_worktrees: false,
                                            remove_caches: true,
                                        },
                                        cx,
                                    ) {
                                        this.status_message = if this.language == Language::Chinese
                                        {
                                            format!(
                                                "已清理 {} 个失效项目、{} 条会话与 {} 项缓存",
                                                rep.removed_projects,
                                                rep.removed_sessions,
                                                rep.removed_cache_entries
                                            )
                                        } else {
                                            format!(
                                                "Cleaned {} project(s), {} session(s), {} cache(s)",
                                                rep.removed_projects,
                                                rep.removed_sessions,
                                                rep.removed_cache_entries
                                            )
                                        };
                                    }
                                })),
                        ),
                ),
        );

        panel = panel.child(
            div()
                .v_flex()
                .w_full()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .bg(rgba(c.card_user_bg))
                .child(
                    div()
                        .text_size(self.ui_text(13.))
                        .font_semibold()
                        .text_color(rgb(c.text_primary))
                        .child(self.tr(
                            "安全配置包导出 / 导入（不含 API Key 与敏感凭证）",
                            "Export / Import Safe Settings Bundle (Secret-Free)",
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(c.muted_foreground))
                        .child(self.tr(
                            "仅包含界面偏好、快捷键、审批规则与自动化任务，自动剔除所有密钥与代理密码。",
                            "Includes UI prefs, keybindings, approval rules & automations with all secrets stripped.",
                        )),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().child(self.settings_field(&self.aux_ui.settings_bundle_path_input, c)))
                        .child(
                            Button::new("export-safe-bundle-btn")
                                .secondary()
                                .small()
                                .h(px(32.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .child(self.tr("导出配置包", "Export Bundle"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_settings_bundle_action(cx);
                                })),
                        )
                        .child(
                            Button::new("import-safe-bundle-btn")
                                .ghost()
                                .small()
                                .h(px(32.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .child(self.tr("导入配置包", "Import Bundle"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.import_settings_bundle_action(cx);
                                })),
                        ),
                )
                .when(!self.aux_ui.settings_bundle_notice.is_empty(), |box_el| {
                    box_el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.muted_foreground))
                            .child(self.aux_ui.settings_bundle_notice.clone()),
                    )
                })
                .child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgba(c.card_border))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .font_medium()
                                .child(self.tr(
                                    "全量会话离线归档 / 增量恢复（自动跳过重复会话 ID）",
                                    "All-Sessions Offline Archive / Incremental Restore",
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().flex_1().child(self.settings_field(&self.aux_ui.session_archive_path_input, c)))
                                .child(
                                    Button::new("export-all-sessions-archive-btn")
                                        .secondary()
                                        .small()
                                        .h(px(32.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .child(self.tr("导出全部会话", "Export All"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.export_all_sessions_archive_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("import-all-sessions-archive-btn")
                                        .ghost()
                                        .small()
                                        .h(px(32.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .child(self.tr("增量恢复", "Import Archive"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.import_sessions_archive_action(cx);
                                        })),
                                ),
                        )
                        .when(!self.aux_ui.session_archive_notice.is_empty(), |box_el| {
                            box_el.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(c.muted_foreground))
                                    .child(self.aux_ui.session_archive_notice.clone()),
                            )
                        }),
                ),
        );

        panel.into_any_element()
    }

    pub(super) fn appearance_settings(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .v_flex()
            .gap(px(16.))
            .child(
                card(c)
                    .child(setting_row(
                        self.tr("主题", "Theme"),
                        self.tr(
                            "选择明亮、暗黑或跟随系统主题",
                            "Choose light, dark, or system theme",
                        ),
                        SettingsSelect::new(
                            "settings-appearance-theme",
                            settings_select(
                                Select::new(&self.settings_ui.settings_appearance_theme),
                                self.ui_text(14.),
                                c,
                            )
                            .w_full()
                            .focus_ring(false)
                            .accessibility_label(self.tr("主题", "Theme")),
                            c,
                            self.preferences.reduced_motion,
                        )
                        .w(px(208.))
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("界面字号", "Interface text size"),
                        self.tr(
                            "12–20 px，默认 14。控制导航、正文与常规控件字号。",
                            "12–20 px (default 14). Controls UI navigation, prose, and controls.",
                        ),
                        interface_font_frame()
                            .child(
                                SettingsField::new(
                                    &self.settings_ui.settings_font_input,
                                    interface_font_input(
                                        Input::new(&self.settings_ui.settings_font_input),
                                        self.ui_text(14.),
                                        c,
                                    )
                                    .aria_label(self.tr("界面字号", "Interface text size")),
                                    c,
                                    self.preferences.reduced_motion,
                                ),
                            )
                            .child(interface_font_unit(self.ui_text(14.), c))
                            .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("代码与 Diff 字号", "Code & Diff font size"),
                        self.tr(
                            "11–20 px，默认 13。独立控制代码块、文件预览与 Git Diff 等宽字号。",
                            "11–20 px (default 13). Independent monospace size for code blocks, file preview, and Git diffs.",
                        ),
                        interface_font_frame()
                            .child(
                                SettingsField::new(
                                    &self.settings_ui.settings_code_font_input,
                                    interface_font_input(
                                        Input::new(&self.settings_ui.settings_code_font_input),
                                        self.ui_text(14.),
                                        c,
                                    )
                                    .aria_label(
                                        self.tr("代码与 Diff 字号", "Code & Diff font size"),
                                    ),
                                    c,
                                    self.preferences.reduced_motion,
                                ),
                            )
                            .child(interface_font_unit(self.ui_text(14.), c))
                            .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("终端字号", "Terminal font size"),
                        self.tr(
                            "11–20 px，默认 13。独立控制嵌入式二叉分屏 PTY 终端与命令输出字号。",
                            "11–20 px (default 13). Independent monospace size for embedded PTY terminals and command output.",
                        ),
                        interface_font_frame()
                            .child(
                                SettingsField::new(
                                    &self.settings_ui.settings_terminal_font_input,
                                    interface_font_input(
                                        Input::new(&self.settings_ui.settings_terminal_font_input),
                                        self.ui_text(14.),
                                        c,
                                    )
                                    .aria_label(self.tr("终端字号", "Terminal font size")),
                                    c,
                                    self.preferences.reduced_motion,
                                ),
                            )
                            .child(interface_font_unit(self.ui_text(14.), c))
                            .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("最大对话与输入框宽度", "Max conversation width"),
                        self.tr(
                            "调整超宽屏幕下的对话流与 Composer 最大列宽（自适应或固定像素上限）。",
                            "Set the maximum conversation and Composer column width on wide displays.",
                        ),
                        div()
                            .h_flex()
                            .flex_wrap()
                            .justify_end()
                            .gap(px(4.))
                            .children(
                                [
                                    (0u16, self.tr("自适应", "Auto")),
                                    (768, "768px"),
                                    (960, "960px"),
                                    (1280, "1280px"),
                                    (1600, "1600px"),
                                ]
                                .into_iter()
                                .map(|(w_px, lbl)| {
                                    let active =
                                        self.preferences.max_conversation_width_px == w_px;
                                    Button::new(format!("appearance-max-conv-w-{w_px}"))
                                        .ghost()
                                        .xsmall()
                                        .selected(active)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.preferences.max_conversation_width_px = w_px;
                                            this.schedule_save(cx);
                                            this.notify_composer(cx);
                                            this.notify_transcript(cx);
                                            let toast_lbl = if w_px == 0 {
                                                this.tr("最大对话宽度：自适应", "Max width: Auto").to_string()
                                            } else {
                                                format!("{}: {w_px}px", this.tr("最大对话宽度", "Max width"))
                                            };
                                            this.push_toast(
                                                crate::toast_stack::ToastKind::Success,
                                                toast_lbl,
                                                None,
                                                cx,
                                            );
                                        }))
                                }),
                            )
                            .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("减少动态效果", "Reduce motion"),
                        self.tr(
                            "减少界面过渡和流式输出动画",
                            "Reduce transitions and streaming motion",
                        ),
                        SettingsSwitch::new(
                            "reduced-motion",
                            self.preferences.reduced_motion,
                            self.preferences.reduced_motion,
                            self.tr("减少动态效果", "Reduce motion").into(),
                            cx.listener(|this, checked: &bool, _, cx| {
                                this.preferences.reduced_motion = *checked;
                                this.settings_ui.settings_saved = true;
                                this.persist_active_session();
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr(
                            "性能调试浮层 (Performance HUD)",
                            "Performance HUD",
                        ),
                        self.tr(
                            "显示实时帧耗时、P95、掉帧率和 GPU/CPU/内存占用；也可用环境变量 CODEX_NATIVE_PERF_HUD=1 或 CODEX_NATIVE_DEBUG=1 临时开启。",
                            "Show live frame time, P95, dropped frames, and GPU/CPU/memory. Can also be enabled with CODEX_NATIVE_PERF_HUD=1 or CODEX_NATIVE_DEBUG=1.",
                        ),
                        SettingsSwitch::new(
                            "performance-hud-enabled",
                            self.preferences.performance_hud_enabled,
                            self.preferences.reduced_motion,
                            self.tr("性能调试浮层", "Performance HUD").into(),
                            cx.listener(|this, checked: &bool, _, cx| {
                                this.preferences.performance_hud_enabled = *checked;
                                this.settings_ui.settings_saved = true;
                                this.persist_active_session();
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(setting_row(
                        self.tr("调试信息", "Debug Info"),
                        self.tr(
                            "复制脱敏的应用版本、渲染后端、显示器刷新率、最近日志与环境诊断报告。",
                            "Copy redacted app version, renderer backend, display refresh, recent log tail, and environment diagnostics.",
                        ),
                        SettingsCommand::new(
                            "copy-debug-info",
                            settings_secondary_button(
                                "copy-debug-info",
                                self.tr("复制调试信息", "Copy Debug Info"),
                                Glyph::Copy,
                                self.ui_text(14.),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.copy_local_diagnostic_report_action(window, cx);
                            })),
                            CommandKind::Neutral,
                            c,
                            self.preferences.reduced_motion,
                        )
                        .into_any_element(),
                        false,
                        c,
                    ))
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child({
                        let crash_summary = crate::diagnostics::inspect_recent_crash_artifacts();
                        let dump_count = crash_summary.crash_dumps.len();
                        let desc = if crash_summary.has_last_crash_log || dump_count > 0 {
                            if self.language == Language::Chinese {
                                format!(
                                    "检测到近期异常退出记录（崩溃日志：{}，系统 CrashDumps 转储：{dump_count} 份）。点击右侧按钮可一键复制包含崩溃摘要与最近日志的脱敏报告。",
                                    if crash_summary.has_last_crash_log { "存在" } else { "无" }
                                )
                            } else {
                                format!(
                                    "Recent crash artifacts detected (panic log: {}, OS CrashDumps: {dump_count}). Copy a redacted crash report for troubleshooting.",
                                    if crash_summary.has_last_crash_log { "present" } else { "none" }
                                )
                            }
                        } else {
                            self.tr(
                                "未检测到近期应用 Panic 崩溃日志或系统 CrashDump 转储；如遇闪退或异常退出，可一键复制完整脱敏诊断包。",
                                "No recent panic crash log or OS CrashDump files detected. Copy a full redacted diagnostic bundle if an unexpected exit occurs.",
                            )
                            .to_string()
                        };
                        setting_row(
                            self.tr("崩溃与异常退出诊断", "Crash & Abnormal Exit Diagnostics"),
                            desc,
                            SettingsCommand::new(
                                "copy-crash-diagnostics",
                                settings_secondary_button(
                                    "copy-crash-diagnostics",
                                    self.tr("复制崩溃诊断", "Copy Crash Report"),
                                    Glyph::Copy,
                                    self.ui_text(14.),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.copy_local_diagnostic_report_action(window, cx);
                                })),
                                CommandKind::Neutral,
                                c,
                                self.preferences.reduced_motion,
                            )
                            .into_any_element(),
                            false,
                            c,
                        )
                    }),
            )
            .into_any_element()
    }
}
