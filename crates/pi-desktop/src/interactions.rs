use super::*;
use desktop_state::{Automation, SavedDesktop};
use gpui_kit::component::notification::Notification;
use pi_agent_core::agent_config::{self, ExportOptions, TrustMode};
use pi_agent_core::ModelConfig;
use std::fs;
use std::time::Duration;
struct CodexConfigImportNotice;
extern crate gpui_kit as gpui;
gpui_kit::actions!(
    application,
    [
        NewTask,
        ToggleSidebar,
        ToggleSearch,
        Settings,
        Dismiss,
        FocusComposer,
        ToggleReview,
        ToggleTerminal,
        EmergencyStop,
        PasteImage,
        TogglePlanMode,
        FindInThread
    ]
);
#[cfg(target_os = "macos")]
macro_rules! primary_key {
    ($suffix:literal) => {
        concat!("cmd-", $suffix)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! primary_key {
    ($suffix:literal) => {
        concat!("ctrl-", $suffix)
    };
}
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(primary_key!("n"), NewTask, Some("Desktop")),
        KeyBinding::new(primary_key!("b"), ToggleSidebar, Some("Desktop")),
        KeyBinding::new(primary_key!("k"), ToggleSearch, Some("Desktop")),
        KeyBinding::new(primary_key!(","), Settings, Some("Desktop")),
        KeyBinding::new(primary_key!("l"), FocusComposer, Some("Desktop")),
        KeyBinding::new("escape", Dismiss, Some("Desktop")),
        KeyBinding::new(primary_key!("shift-d"), ToggleReview, Some("Desktop")),
        KeyBinding::new(primary_key!("j"), ToggleTerminal, Some("Desktop")),
        KeyBinding::new(primary_key!("shift-v"), PasteImage, Some("Desktop")),
        KeyBinding::new(primary_key!("shift-p"), TogglePlanMode, Some("Desktop")),
        KeyBinding::new(primary_key!("f"), FindInThread, Some("Desktop")),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-escape"
            } else {
                "ctrl-alt-escape"
            },
            EmergencyStop,
            Some("Desktop"),
        ),
    ]);
}

pub fn shortcut_action_choices(chinese: bool) -> [(&'static str, &'static str); 9] {
    if chinese {
        [
            ("new_task", "新任务"),
            ("toggle_sidebar", "显示/隐藏侧栏"),
            ("toggle_search", "搜索任务"),
            ("settings", "设置"),
            ("focus_composer", "聚焦输入框"),
            ("toggle_review", "审查更改"),
            ("toggle_terminal", "命令输出"),
            ("paste_image", "粘贴图片"),
            ("toggle_plan_mode", "切换计划模式"),
        ]
    } else {
        [
            ("new_task", "New Task"),
            ("toggle_sidebar", "Toggle Sidebar"),
            ("toggle_search", "Toggle Search"),
            ("settings", "Settings"),
            ("focus_composer", "Focus Composer"),
            ("toggle_review", "Toggle Review"),
            ("toggle_terminal", "Toggle Terminal"),
            ("paste_image", "Paste Image"),
            ("toggle_plan_mode", "Toggle Plan Mode"),
        ]
    }
}

pub fn apply_custom_keybindings(
    overrides: &std::collections::HashMap<String, String>,
    cx: &mut App,
) {
    let mut bindings = Vec::new();
    for (action_key, combo) in overrides {
        let trimmed = combo.trim();
        if trimmed.is_empty() {
            continue;
        }
        let static_combo: &'static str = Box::leak(trimmed.to_string().into_boxed_str());
        match action_key.as_str() {
            "new_task" => bindings.push(KeyBinding::new(static_combo, NewTask, Some("Desktop"))),
            "toggle_sidebar" => bindings.push(KeyBinding::new(static_combo, ToggleSidebar, Some("Desktop"))),
            "toggle_search" => bindings.push(KeyBinding::new(static_combo, ToggleSearch, Some("Desktop"))),
            "settings" => bindings.push(KeyBinding::new(static_combo, Settings, Some("Desktop"))),
            "focus_composer" => bindings.push(KeyBinding::new(static_combo, FocusComposer, Some("Desktop"))),
            "toggle_review" => bindings.push(KeyBinding::new(static_combo, ToggleReview, Some("Desktop"))),
            "toggle_terminal" => bindings.push(KeyBinding::new(static_combo, ToggleTerminal, Some("Desktop"))),
            "paste_image" => bindings.push(KeyBinding::new(static_combo, PasteImage, Some("Desktop"))),
            "toggle_plan_mode" => bindings.push(KeyBinding::new(static_combo, TogglePlanMode, Some("Desktop"))),
            _ => {}
        }
    }
    if !bindings.is_empty() {
        cx.bind_keys(bindings);
    }
}
impl PiDesktopApp {
    pub fn receive_agentconfig_url(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_settings = true;
        self.settings_section = settings::Section::AgentConfig;
        self.settings_expanded_cards.insert("advanced-sync");
        match agentconfig_sources::subscription_source(url) {
            Ok(Some(source)) => self.fetch_agentconfig_source(source, window, cx),
            Ok(None) => {
                self.stage_agentconfig(agent_config::bundle_from_deep_link(url), window, cx)
            }
            Err(error) => self.stage_agentconfig(Err(error), window, cx),
        }
        if self.agentconfig_pending_preview.is_some() {
            self.agentconfig_url_input
                .update(cx, |input, cx| input.clean(window, cx));
        }
        window.activate_window();
        cx.activate(true);
    }

    pub fn import_agentconfig_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.agentconfig_url_input.read(cx).value().to_string();
        if url.trim().starts_with("https:") {
            self.fetch_agentconfig_source(url.trim().to_owned(), window, cx);
        } else {
            self.receive_agentconfig_url(url.trim(), window, cx);
        }
    }

    pub(crate) fn stage_agentconfig(
        &mut self,
        bundle: anyhow::Result<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.agentconfig_fetch_generation = self.agentconfig_fetch_generation.wrapping_add(1);
        if let Some(worker) = self.agentconfig_fetch_abort.take() {
            worker.abort();
        }
        self.agentconfig_fetching = false;
        self.agentconfig_remove_target = None;
        self.agentconfig_pending_source = None;
        self.agentconfig_source_checked_at = None;
        self.agentconfig_pending_target = None;
        self.agentconfig_pending_original = None;
        self.agentconfig_pending_raw = None;
        self.agentconfig_pending_preview = None;
        self.agentconfig_resolved_import = None;
        self.agentconfig_password_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig_backup_password_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig_backup_expanded = false;
        match bundle.and_then(|raw| Ok((agent_config::preview_bundle(&raw)?, raw))) {
            Ok((preview, raw)) => {
                let mut models = vec![SharedString::from(
                    self.tr("不更改当前模型", "Keep current model"),
                )];
                models.extend(
                    preview
                        .models
                        .iter()
                        .map(|model| SharedString::from(format!("{}/{}", model.provider, model.id)))
                        .collect::<Vec<_>>(),
                );
                self.agentconfig_model_select.update(cx, |select, cx| {
                    select.set_items(models, window, cx);
                    select.set_selected_index(Some(IndexPath::new(0)), window, cx);
                });
                self.agentconfig_pending_raw = Some(raw);
                let can_resolve = !preview.requires_password;
                self.agentconfig_pending_preview = Some(preview);
                self.agentconfig_status.clear();
                if can_resolve {
                    self.preview_agentconfig(cx);
                }
            }
            Err(_) => {
                self.agentconfig_status = self.tr(
                    "配置无效，请检查链接或文件的格式、版本与完整性。",
                    "Invalid configuration. Check the link or file format, version and completeness.",
                ).into();
            }
        }
        cx.notify();
    }

    pub fn cancel_agentconfig(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agentconfig_fetch_generation = self.agentconfig_fetch_generation.wrapping_add(1);
        if let Some(worker) = self.agentconfig_fetch_abort.take() {
            worker.abort();
        }
        self.agentconfig_fetching = false;
        self.agentconfig_remove_target = None;
        self.agentconfig_pending_source = None;
        self.agentconfig_source_checked_at = None;
        self.agentconfig_pending_target = None;
        self.agentconfig_pending_original = None;
        self.agentconfig_pending_raw = None;
        self.agentconfig_pending_preview = None;
        self.agentconfig_resolved_import = None;
        self.agentconfig_password_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig_url_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig_status.clear();
        cx.notify();
    }

    pub fn copy_agentconfig_link(&mut self, cx: &mut Context<Self>) {
        let config = ModelConfig {
            provider: "openai-compatible".into(),
            model: self.model_identifier.clone(),
            api_base: Some(self.api_base.clone()),
            api_key: None,
            ..ModelConfig::default()
        };
        match agent_config::export_bundle(&config, &[], ExportOptions::default()) {
            Ok((_, link)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(link));
                self.agentconfig_utility_status = self
                    .tr(
                        "分享链接已复制，不含凭据",
                        "Shared link copied (no credentials)",
                    )
                    .into();
            }
            Err(error) => {
                self.agentconfig_utility_status =
                    format!("{}: {error}", self.tr("分享失败", "Sharing failed"));
            }
        }
        cx.notify();
    }

    pub fn register_agentconfig_links(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "windows")]
        let registration = Task::ready(installer::register_agentconfig_protocol());
        #[cfg(not(target_os = "windows"))]
        let registration = cx.register_url_scheme(agent_config::DEEP_LINK_SCHEME);
        cx.spawn(async move |this, cx| {
            let registration = registration.await;
            let _ = this.update(cx, |this, cx| {
                this.agentconfig_utility_status = match registration {
                    Ok(()) => this
                        .tr("链接打开方式已注册", "Link handler registered")
                        .into(),
                    Err(error) => {
                        format!("{}: {error}", this.tr("注册失败", "Registration failed"))
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn import_agentconfig(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_agentconfig(window, cx);
        self.agentconfig_fetching = true;
        let generation = self.agentconfig_fetch_generation;
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import AgentConfig bundle".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<Option<String>> = async {
                let selected = receiver.await??;
                let Some(path) = selected.and_then(|paths| paths.into_iter().next()) else {
                    return Ok(None);
                };
                cx.background_executor()
                    .spawn(async move { agentconfig_links::read_bundle_file(&path).map(Some) })
                    .await
            }.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if generation != this.agentconfig_fetch_generation {
                    return;
                }
                this.agentconfig_fetching = false;
                match result {
                    Ok(Some(raw)) => this.stage_agentconfig(Ok(raw), window, cx),
                    Ok(None) => {}
                    Err(_) => {
                        this.agentconfig_status = this.tr(
                            "无法读取配置文件，请检查文件类型、权限与大小。",
                            "Could not read configuration. Check the file type, permissions and size.",
                        ).into();
                        cx.notify();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn preview_agentconfig(&mut self, cx: &mut Context<Self>) {
        self.agentconfig_resolved_import = None;
        let Some(raw) = self.agentconfig_pending_raw.clone() else {
            self.agentconfig_status = self
                .tr(
                    "请先导入 AgentConfig 链接或文件。",
                    "Import an AgentConfig link or file first.",
                )
                .into();
            cx.notify();
            return;
        };
        let password = self
            .agentconfig_password_input
            .read(cx)
            .unmask_value()
            .to_string();
        let password = (!password.trim().is_empty()).then_some(password.as_str());
        let selected_index = self
            .agentconfig_model_select
            .read(cx)
            .selected_index(cx)
            .and_then(|index| index.row.checked_sub(1));
        let imported = match agentconfig_links::resolve_import(&raw, password, selected_index) {
            Ok(imported) => imported,
            Err(error) => {
                self.agentconfig_status = match error {
                    agentconfig_links::ImportFailure::InvalidBundle(_) => self.tr(
                        "配置内容或解密密码不正确，请检查后重试。",
                        "The configuration or password is invalid. Check it and try again.",
                    ),
                    agentconfig_links::ImportFailure::InvalidEndpoint => self.tr(
                        "所选模型缺少有效的 HTTP(S) 服务地址，无法应用。请更换配置包。",
                        "The selected model has no valid HTTP(S) service URL. Use another bundle.",
                    ),
                }
                .into();
                cx.notify();
                return;
            }
        };
        self.agentconfig_resolved_import = Some(imported);
        self.agentconfig_status.clear();
        cx.notify();
    }

    pub fn apply_agentconfig(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_saved = false;
        let Some(imported) = self.agentconfig_resolved_import.clone() else {
            self.agentconfig_status = self
                .tr(
                    "请先解密并预览变更。",
                    "Preview the resolved changes first.",
                )
                .into();
            cx.notify();
            return;
        };
        if self.storage_read_failed {
            self.agentconfig_status = self
                .tr(
                    "本地配置无法读取，导入已停止以保护已有数据。",
                    "Local storage could not be read. Import stopped to protect existing data.",
                )
                .into();
            cx.notify();
            return;
        }
        if let Err(error) = self.save_agentconfig_bundle(imported.model_config.as_ref()) {
            self.agentconfig_status = error.to_string();
            cx.notify();
            return;
        }
        if let Some(config) = imported.model_config {
            self.activate_agentconfig_model(config, window, cx);
        }
        self.agentconfig_pending_raw = None;
        self.agentconfig_pending_preview = None;
        self.agentconfig_resolved_import = None;
        self.agentconfig_pending_source = None;
        self.agentconfig_source_checked_at = None;
        self.agentconfig_pending_target = None;
        self.agentconfig_pending_original = None;
        self.agentconfig_password_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig_url_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig_status = self
            .tr("配置包已导入。", "Configuration bundle imported.")
            .into();
        self.settings_saved = true;
        cx.notify();
    }

    fn activate_agentconfig_model(
        &mut self,
        config: ModelConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let uses_responses = config.uses_responses_api();
        self.model_identifier = config.model.clone();
        // A shared link must not send an existing provider's key to a new endpoint.
        self.api_base = config.api_base.unwrap_or_default();
        self.api_key = config.api_key.unwrap_or_default();
        let ch_id = self.provider_registry.add_channel(
            pi_agent_core::provider_registry::ChannelProfile {
                id: String::new(),
                name: format!("AgentConfig ({})", self.model_identifier),
                base_url: self.api_base.clone(),
                wire_api: if uses_responses {
                    pi_agent_core::provider_registry::WireApi::Responses
                } else {
                    pi_agent_core::provider_registry::WireApi::ChatCompletions
                },
                enabled: true,
                source: pi_agent_core::provider_registry::ChannelSource::AgentConfig,
                created_at: desktop_state::now(),
            },
            &[(self.model_identifier.as_str(), self.model_identifier.as_str())],
        );
        if !self.api_key.trim().is_empty() {
            let store = CredentialStore::new(CredentialStore::default_path());
            let _ = store.save_channel_key(
                &ch_id,
                pi_agent_core::auth::StoredApiKey {
                    api_key: self.api_key.clone(),
                    api_base: (!self.api_base.trim().is_empty()).then(|| self.api_base.clone()),
                },
            );
        }
        let key = pi_agent_core::provider_registry::model_key_for(
            &pi_agent_core::provider_registry::ModelSource::Channel { channel_id: ch_id },
            &self.model_identifier,
        );
        self.provider_registry.set_active_model_by_key(&key);
        self.save_provider_registry();
        self.settings_base_input.update(cx, |input, cx| {
            input.set_value(self.api_base.clone(), window, cx)
        });
        self.settings_model_input.update(cx, |input, cx| {
            input.set_value(self.model_identifier.clone(), window, cx)
        });
        self.settings_key_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.preferences.api_base = Some(self.api_base.clone());
        self.preferences.allow_environment_credentials = false;
        self.preferences.model = self.model_identifier.clone();
    }

    pub fn export_agentconfig(
        &mut self,
        include_credentials: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let password = self
            .agentconfig_backup_password_input
            .read(cx)
            .unmask_value()
            .to_string();
        if include_credentials && password.trim().is_empty() {
            self.agentconfig_utility_status = self
                .tr(
                    "包含凭据的备份必须设置密码。",
                    "A password is required for credential backups.",
                )
                .into();
            cx.notify();
            return;
        }
        let config = ModelConfig {
            provider: "openai-compatible".into(),
            model: self.model_identifier.clone(),
            api_base: Some(self.api_base.clone()),
            api_key: (!self.api_key.trim().is_empty()).then_some(self.api_key.clone()),
            temperature: 0.2,
            max_tokens: Some(8192),
        };
        let options = ExportOptions {
            label: Some(format!("{} setup", self.identity.brand_name)),
            trust: if include_credentials {
                TrustMode::Self_
            } else {
                TrustMode::Shared
            },
            password: include_credentials.then_some(password),
            include_credentials,
        };
        let (raw, _deep_link) =
            match agent_config::export_bundle(&config, self.skill_registry.skills(), options) {
                Ok(bundle) => bundle,
                Err(error) => {
                    self.agentconfig_utility_status =
                        format!("{}: {error}", self.tr("导出失败", "Export failed"));
                    cx.notify();
                    return;
                }
            };
        let receiver = cx.prompt_for_new_path(&self.workspace_dir, Some("codex-native.acfg"));
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(Ok(Some(path))) => match fs::write(&path, raw) {
                        Ok(()) => {
                            this.agentconfig_utility_status =
                                format!("{}: {}", this.tr("已导出", "Exported"), path.display());
                        }
                        Err(error) => {
                            this.agentconfig_utility_status =
                                format!("{}: {error}", this.tr("导出失败", "Export failed"));
                        }
                    },
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.agentconfig_utility_status =
                            format!("{}: {error}", this.tr("导出失败", "Export failed"));
                    }
                    Err(error) => {
                        this.agentconfig_utility_status =
                            format!("{}: {error}", this.tr("导出失败", "Export failed"));
                    }
                }
                if include_credentials {
                    this.agentconfig_backup_password_input
                        .update(cx, |input, cx| input.clean(window, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn import_codex_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_executing {
            self.settings_error = self
                .tr(
                    "当前会话正在运行，完成或停止后再导入。",
                    "Finish or stop the active turn before importing.",
                )
                .into();
            cx.notify();
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("导入 Codex 会话", "Import Codex session").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<Option<Session>> = async {
                let selected = receiver.await??;
                let Some(path) = selected.and_then(|paths| paths.into_iter().next()) else {
                    return Ok(None);
                };
                cx.background_executor()
                    .spawn(async move {
                        let raw = fs::read_to_string(path)?;
                        Session::import_codex_json(&raw)
                    })
                    .await
                    .map(Some)
            }
            .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Some(session)) => this.activate_imported_session(session, window, cx),
                Ok(None) => {}
                Err(error) => {
                    this.settings_error =
                        format!("{}: {error:#}", this.tr("导入失败", "Import failed"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn export_codex_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = match serde_json::to_string_pretty(&self.session.export_codex_value()) {
            Ok(raw) => raw,
            Err(error) => {
                self.settings_error = format!("{}: {error}", self.tr("导出失败", "Export failed"));
                cx.notify();
                return;
            }
        };
        let receiver = cx.prompt_for_new_path(&self.workspace_dir, Some("codex-session.json"));
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            let _ = this.update_in(cx, |this, _, cx| {
                match result {
                    Ok(Ok(Some(path))) => match fs::write(&path, raw) {
                        Ok(()) => {
                            this.settings_error = format!(
                                "{}: {}",
                                this.tr("会话已导出", "Session exported"),
                                path.display()
                            );
                        }
                        Err(error) => {
                            this.settings_error =
                                format!("{}: {error}", this.tr("导出失败", "Export failed"));
                        }
                    },
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.settings_error =
                            format!("{}: {error}", this.tr("导出失败", "Export failed"));
                    }
                    Err(error) => {
                        this.settings_error =
                            format!("{}: {error}", this.tr("导出失败", "Export failed"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn dismiss_codex_import_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.codex_import_prompt_dismissed = true;
        self.codex_import_candidate = None;
        self.show_onboard_banner = false;
        self.persist_active_session();
        self.root_focus.focus(window, cx);
        cx.notify();
    }

    pub fn import_codex_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bundle = match pi_agent_core::codex_config::discover_all_default() {
            Ok(Some(bundle)) => bundle,
            Ok(None) => {
                let message: String = self
                    .tr(
                        "未在 ~/.codex 找到可导入的渠道、API Key 或账户。",
                        "No importable providers, API keys, or accounts found in ~/.codex.",
                    )
                    .into();
                self.settings_error = message.clone();
                self.settings_saved = false;
                if !self.show_settings {
                    window.push_notification(
                        Notification::error(message).id::<CodexConfigImportNotice>(),
                        cx,
                    );
                }
                cx.notify();
                return;
            }
            Err(error) => {
                let message = format!(
                    "{}: {error:#}",
                    self.tr("读取 Codex 配置失败", "Could not read Codex config")
                );
                self.settings_error = message.clone();
                self.settings_saved = false;
                if !self.show_settings {
                    window.push_notification(
                        Notification::error(message).id::<CodexConfigImportNotice>(),
                        cx,
                    );
                }
                cx.notify();
                return;
            }
        };

        let store = CredentialStore::new(CredentialStore::default_path());
        let import_summary = match self.provider_registry.import_codex_bundle(&bundle, &store) {
            Ok(summary) => summary,
            Err(error) => {
                self.settings_error = format!(
                    "{}: {error:#}",
                    self.tr("保存 Codex 凭据失败", "Could not save Codex credentials")
                );
                cx.notify();
                return;
            }
        };
        let _ = self.provider_registry_store.save(&self.provider_registry);
        self.sync_active_target_to_fields(window, cx);

        let shell_env =
            pi_agent_core::load_shell_environment_policy(&bundle.source_dir);
        if !shell_env.is_default() {
            self.preferences.managed_shell_env_policy = Some(shell_env.clone());
            self.codex_shell_env_policy = shell_env;
            self.codex_shell_env_from_managed = true;
        }
        let catalog = pi_agent_core::load_model_catalog(&bundle.source_dir);
        if !catalog.is_empty() {
            let context_overrides: Vec<(String, usize)> = catalog
                .iter()
                .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
                .collect();
            if !context_overrides.is_empty() {
                pi_agent_core::compact::register_model_context_windows(&context_overrides);
            }
            self.preferences.managed_model_catalog = catalog.clone();
            self.codex_model_catalog = catalog;
            self.codex_model_catalog_from_managed = true;
        }

        self.preferences.allow_environment_credentials = false;
        self.preferences.codex_import_prompt_dismissed = true;
        self.codex_import_candidate = None;
        if self.has_active_model_credential() || !self.api_key.trim().is_empty() {
            self.show_onboard_banner = false;
        }
        self.persist_active_session();

        let summary = match self.language {
            Language::Chinese => format!(
                "已从 Codex 导入：新增 {} 个渠道（更新 {} 个），新增 {} 个账户（更新 {} 个），新增 {} 个模型。",
                import_summary.channels_added,
                import_summary.channels_updated,
                import_summary.accounts_added,
                import_summary.accounts_updated,
                import_summary.models_added
            ),
            Language::English => format!(
                "Imported from Codex: {} channel(s) added ({} updated), {} account(s) added ({} updated), {} model(s) added.",
                import_summary.channels_added,
                import_summary.channels_updated,
                import_summary.accounts_added,
                import_summary.accounts_updated,
                import_summary.models_added
            ),
        };
        self.status_message = summary.clone();
        self.settings_error.clear();
        self.settings_saved = true;
        window.push_notification(
            Notification::new()
                .id::<CodexConfigImportNotice>()
                .message(summary),
            cx,
        );
        cx.notify();
    }

    fn activate_imported_session(
        &mut self,
        mut session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !session.engine.is_compiled() {
            session.set_engine(pi_agent_core::EngineKind::default());
        }
        self.persist_active_session();
        self.remember_scroll();
        let id = session.id.clone();
        self.session_summaries.insert(
            id.clone(),
            desktop_state::SessionSummary::from_session(&session),
        );
        self.session_history.insert(id.clone(), session.clone());
        self.session = session;
        self.touch_session_lru(&id);
        self.transcript_visible_limit = workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
        self.transcript_window_anchor = None;
        self.clear_session_ephemeral_ui_caches();
        if let Some(entry) = self.conversations.iter_mut().find(|entry| entry.id == id) {
            entry.title = self.session.title.clone();
        } else {
            self.conversations.insert(
                0,
                ConversationItem {
                    id: id.clone(),
                    title: self.session.title.clone(),
                    is_active: true,
                },
            );
        }
        for entry in &mut self.conversations {
            entry.is_active = entry.id == id;
        }
        self.transcript_list = self.new_transcript_list(cx);
        self.scroll_pinned = true;
        self.restore_task_state();
        self.input_state.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        self.settings_engine.update(cx, |state, cx| {
            state.set_selected_index(
                Some(IndexPath::new(settings::engine_index(self.session.engine))),
                window,
                cx,
            );
        });
        self.preferences.engine = self.session.engine;
        self.preferences.policy_profile = match self.session.engine {
            pi_agent_core::EngineKind::CodexCompatible => pi_agent_core::PolicyProfile::CodexStrict,
            pi_agent_core::EngineKind::PiNative => pi_agent_core::PolicyProfile::PiBalanced,
        };
        self.show_settings = false;
        self.selected_nav = "chat";
        self.status_message = self
            .tr("Codex 会话已导入。", "Codex session imported.")
            .into();
        self.settings_error.clear();
        self.persist_active_session();
        cx.notify();
    }

    pub(super) fn open_codex_import_wizard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project_menu_open = false;
        self.show_settings = true;
        self.settings_section = settings::Section::Providers;
        self.provider_tab = settings::ProviderTab::CodexSync;
        self.codex_sync_drawer_open = true;
        if self.codex_import_discovery.is_none() && !self.codex_import_scanning {
            self.scan_codex_home(None, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn scan_codex_home(
        &mut self,
        explicit_dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.codex_import_scanning || self.codex_import_running {
            return;
        }
        let target = explicit_dir.or_else(pi_agent_core::codex_import::default_codex_home);
        let Some(codex_home) = target else {
            self.codex_import_error = self
                .tr(
                    "未找到默认的 ~/.codex 目录，请手动选择。",
                    "Could not locate ~/.codex automatically; please choose a folder.",
                )
                .into();
            cx.notify();
            return;
        };
        self.codex_import_scanning = true;
        self.codex_import_error.clear();
        self.codex_import_status = format!(
            "{} {}...",
            self.tr("正在扫描", "Scanning"),
            codex_home.display()
        );
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    pi_agent_core::codex_import::discover_codex_home(&codex_home)
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.codex_import_scanning = false;
                match result {
                    Ok(discovery) => {
                        let mut selected = HashSet::new();
                        for project in &discovery.projects {
                            if project.exists_on_disk
                                && (project.active_session_count > 0
                                    || project.archived_session_count > 0)
                            {
                                selected.insert(project.root_path.clone());
                            }
                        }
                        let total_projects = discovery.projects.len();
                        let total_threads = discovery
                            .threads
                            .iter()
                            .filter(|t| !t.is_subagent)
                            .count();
                        this.codex_import_selected_projects = selected;
                        this.codex_import_status = match this.language {
                            Language::Chinese => format!(
                                "在 {} 中发现 {total_projects} 个项目、{total_threads} 条会话。",
                                discovery.codex_home.display()
                            ),
                            Language::English => format!(
                                "Found {total_projects} projects and {total_threads} sessions in {}.",
                                discovery.codex_home.display()
                            ),
                        };
                        this.codex_import_error.clear();
                        this.codex_import_discovery = Some(discovery);
                    }
                    Err(error) => {
                        this.codex_import_status.clear();
                        this.codex_import_error = format!(
                            "{}: {error:#}",
                            this.tr("扫描 Codex 目录失败", "Failed to scan Codex directory")
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn pick_codex_home_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.codex_import_scanning || self.codex_import_running {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                self.tr(
                    "选择 Codex 数据目录 (.codex)",
                    "Select Codex data folder (.codex)",
                )
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let selected = receiver
                .await
                .ok()
                .and_then(|res| res.ok())
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            if let Some(dir) = selected {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.scan_codex_home(Some(dir), window, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn toggle_codex_import_project(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.codex_import_selected_projects.remove(&path) {
            self.codex_import_selected_projects.insert(path);
        }
        cx.notify();
    }

    pub(super) fn select_all_codex_import_projects(&mut self, cx: &mut Context<Self>) {
        if let Some(ref discovery) = self.codex_import_discovery {
            self.codex_import_selected_projects = discovery
                .projects
                .iter()
                .filter(|p| p.exists_on_disk)
                .map(|p| p.root_path.clone())
                .collect();
            cx.notify();
        }
    }

    pub(super) fn clear_codex_import_projects(&mut self, cx: &mut Context<Self>) {
        self.codex_import_selected_projects.clear();
        cx.notify();
    }

    pub(super) fn close_codex_import_preview(&mut self, cx: &mut Context<Self>) {
        if self.codex_import_running {
            return;
        }
        self.codex_import_discovery = None;
        self.codex_import_selected_projects.clear();
        self.codex_import_error.clear();
        cx.notify();
    }

    pub(super) fn relocate_codex_import_project(
        &mut self,
        old_root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                self.tr(
                    "选择该 Codex 项目的新本地工作目录",
                    "Select new local working directory for this Codex project",
                )
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(picked) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, _, cx| {
                this.codex_import_selected_projects.insert(old_root.clone());
                this.codex_import_relocations.insert(old_root, picked);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn run_codex_bulk_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_executing
            || self.codex_import_running
            || self.codex_import_scanning
            || self.codex_import_selected_projects.is_empty()
        {
            return;
        }
        let Some(discovery) = self.codex_import_discovery.clone() else {
            return;
        };
        let selected = self.codex_import_selected_projects.clone();
        let relocations = self.codex_import_relocations.clone();
        let options = pi_agent_core::codex_import::CodexImportOptions {
            include_archived: self.codex_import_include_archived,
            include_subagents: false,
            include_exec: self.codex_import_include_exec,
            max_sessions_per_project: None,
            keep_raw_events: false,
        };
        let policy = if self.codex_import_update_existing {
            codex_import::ConflictPolicy::UpdateIfNewer
        } else {
            codex_import::ConflictPolicy::SkipExisting
        };
        let current_workspace = self.workspace_dir.clone();
        let source_codex_home = discovery.codex_home.clone();

        self.codex_import_running = true;
        self.codex_import_error.clear();
        self.codex_import_status = self
            .tr(
                "正在导入选中的项目与会话...",
                "Importing selected projects and sessions...",
            )
            .into();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    codex_import::run_codex_import_background_with_relocations(
                        discovery,
                        selected,
                        HashSet::new(),
                        relocations,
                        options,
                        policy,
                        current_workspace,
                    )
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.codex_import_running = false;
                let mut summary = outcome.summary;

                for alias in outcome.current_workspace_aliases {
                    let alias_key = pi_agent_core::codex_import::normalize_project_key(&alias);
                    let present = this.project_overrides.codex_source_roots.iter().any(|p| {
                        pi_agent_core::codex_import::normalize_project_key(std::path::Path::new(p))
                            == alias_key
                    });
                    if !present {
                        this.project_overrides
                            .codex_source_roots
                            .push(alias.to_string_lossy().into_owned());
                    }
                }

                if !outcome.current_workspace_sessions.is_empty() {
                    if this.storage_read_failed {
                        summary.errors.push(
                            this.tr(
                                "当前项目历史读取异常，已跳过写入当前工作区。",
                                "Current workspace history could not be read; skipped merging into active workspace.",
                            )
                            .into(),
                        );
                    } else {
                        let stats = codex_import::merge_sessions_into_map(
                            &mut this.session_history,
                            outcome.current_workspace_sessions,
                            policy,
                        );
                        summary.imported_sessions += stats.imported;
                        summary.updated_sessions += stats.updated;
                        summary.skipped_sessions += stats.skipped;
                        if let Some(updated_active) = this.session_history.get(&this.session.id) {
                            this.session = updated_active.clone();
                        }
                        for s in this.session_history.values() {
                            this.session_summaries.insert(
                                s.id.clone(),
                                desktop_state::SessionSummary::from_session(s),
                            );
                        }
                        let mut restored: Vec<&desktop_state::SessionSummary> =
                            this.session_summaries.values().collect();
                        restored.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
                        this.conversations = restored
                            .into_iter()
                            .map(|entry| ConversationItem {
                                is_active: entry.id == this.session.id,
                                id: entry.id.clone(),
                                title: entry.title.clone(),
                            })
                            .collect();
                        this.persist_active_session();
                    }
                }

                if !outcome.registry_entries.is_empty() {
                    cx.emit(projects::ProjectEvent::SyncRoots(outcome.registry_entries));
                }

                this.codex_import_status = match this.language {
                    Language::Chinese => format!(
                        "导入完成：登记 {} 个项目，新增 {} 条会话，更新 {} 条，跳过 {} 条重复。",
                        summary.projects_registered,
                        summary.imported_sessions,
                        summary.updated_sessions,
                        summary.skipped_sessions
                    ),
                    Language::English => format!(
                        "Import complete: {} projects registered, {} sessions imported, {} updated, {} skipped.",
                        summary.projects_registered,
                        summary.imported_sessions,
                        summary.updated_sessions,
                        summary.skipped_sessions
                    ),
                };
                if this.codex_import_full_migration {
                    let eco_summary = this.migrate_codex_ecosystem_from(source_codex_home, cx);
                    if !eco_summary.is_empty() {
                        this.codex_import_status.push(' ');
                        this.codex_import_status.push_str(&eco_summary);
                    }
                }
                if !summary.errors.is_empty() {
                    this.codex_import_error = summary.errors.join(" | ");
                } else if !summary.warnings.is_empty() {
                    let count = summary.warnings.len();
                    let sample = summary.warnings.first().cloned().unwrap_or_default();
                    this.codex_import_error = match this.language {
                        Language::Chinese => format!("{count} 条提示：{sample}"),
                        Language::English => format!("{count} notice(s): {sample}"),
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn touch_session_lru(&mut self, id: &str) {
        self.session_lru.retain(|existing| existing != id);
        self.session_lru.push_back(id.to_string());
    }

    pub(crate) fn ensure_session_loaded(&mut self, id: &str) -> bool {
        if self.session.id == id || self.session_history.contains_key(id) {
            self.touch_session_lru(id);
            return true;
        }
        if !self.session_summaries.contains_key(id) {
            return false;
        }
        let loaded = {
            let store = self._store.lock().unwrap();
            store.load_session(id)
        };
        match loaded {
            Ok(Some(mut session)) => {
                if !session.engine.is_compiled() {
                    session.set_engine(pi_agent_core::EngineKind::default());
                }
                execution::reconcile_interrupted_tools(&mut session.messages);
                self.last_saved_session_sigs
                    .insert(id.to_string(), session_change_sig(&session));
                self.last_saved_watermarks.insert(
                    id.to_string(),
                    SavedSessionWatermark::for_session(&session),
                );
                self.externalized_session_ids.insert(id.to_string());
                self.session_summaries.insert(
                    id.to_string(),
                    desktop_state::SessionSummary::from_session(&session),
                );
                self.session_history.insert(id.to_string(), session);
                self.touch_session_lru(id);
                self.evict_cold_sessions();
                true
            }
            Ok(None) => false,
            Err(err) => {
                tracing::warn!("Failed lazy-loading session {id}: {err}");
                false
            }
        }
    }

    fn evict_cold_sessions(&mut self) {
        const MAX_LOADED_INACTIVE_SESSIONS: usize = 6;
        while self.session_history.len() > MAX_LOADED_INACTIVE_SESSIONS + 1 {
            let candidate = self
                .session_lru
                .iter()
                .find(|id| {
                    let id_str = id.as_str();
                    id_str != self.session.id
                        && !self.active_runs.contains_key(id_str)
                        && self.externalized_session_ids.contains(id_str)
                        && self.session_history.get(id_str).is_some_and(|s| {
                            self.last_saved_session_sigs.get(id_str).copied()
                                == Some(session_change_sig(s))
                        })
                })
                .cloned();
            let Some(evict_id) = candidate else {
                break;
            };
            if let Some(removed) = self.session_history.remove(&evict_id) {
                self.session_summaries.insert(
                    evict_id.clone(),
                    desktop_state::SessionSummary::from_session(&removed),
                );
            }
            self.session_lru.retain(|id| id != &evict_id);
        }
    }

    pub(crate) fn desktop_meta_snapshot(&self) -> desktop_state::SavedDesktopMeta {
        let mut session_summaries = self.session_summaries.clone();
        let mut session_files: HashMap<String, String> = session_summaries
            .keys()
            .map(|id| (id.clone(), desktop_state::Store::session_filename(id)))
            .collect();
        for (id, session) in &self.session_history {
            if id == &self.session.id {
                continue;
            }
            session_summaries.insert(
                id.clone(),
                desktop_state::SessionSummary::from_session(session),
            );
            session_files.insert(id.clone(), desktop_state::Store::session_filename(id));
        }
        session_summaries.insert(
            self.session.id.clone(),
            desktop_state::SessionSummary::from_session(&self.session),
        );
        session_files.insert(
            self.session.id.clone(),
            desktop_state::Store::session_filename(&self.session.id),
        );
        desktop_state::SavedDesktopMeta {
            preferences: self.preferences.clone(),
            session_summaries,
            session_files,
            task_states: self.task_states.clone(),
            active_id: self.session.id.clone(),
            drafts: self.drafts.clone(),
            draft_skills: self.draft_skills.clone(),
            draft_files: self.draft_files.clone(),
            draft_images: self.draft_images.clone(),
            plan_mode_sessions: self.plan_mode_sessions.clone(),
            expanded_tools: self.expanded_tools.clone(),
            automations: self.automations.clone(),
            automation_inbox: self.automation_inbox.clone(),
            automation_runs: self.automation_runs.clone(),
            project_overrides: self.project_overrides.clone(),
            approval_rules: self.approval_rules.clone(),
            project_approval_rules: self.project_approval_rules.clone(),
            lifecycle_hooks: self.lifecycle_hooks.clone(),
            disabled_skills: self.disabled_skills.clone(),
            usage_ledger: self.usage_ledger.clone(),
            agentconfig_configurations: self.agentconfig_configurations.clone(),
        }
    }

    pub(crate) fn build_save_delta_ops(
        &mut self,
    ) -> (
        desktop_state::SavedDesktopMeta,
        HashMap<String, desktop_state::SessionSaveOp>,
        HashSet<String>,
    ) {
        const MAX_JOURNAL_ENTRIES_BEFORE_COMPACT: usize = 64;

        self.capture_task_state();
        let mut dirty_ops = HashMap::new();

        let classify = |id: &str,
                        session: &Session,
                        sigs: &mut HashMap<String, u64>,
                        watermarks: &mut HashMap<String, SavedSessionWatermark>,
                        externalized: &mut HashSet<String>|
         -> Option<desktop_state::SessionSaveOp> {
            let sig = session_change_sig(session);
            let is_external = externalized.contains(id);
            if sigs.get(id).copied() == Some(sig) && is_external {
                return None;
            }
            let header_sig = session_header_sig(session);
            let msg_count = session.messages.len();
            let op = match watermarks.get(id) {
                Some(prev)
                    if is_external
                        && prev.header_sig == header_sig
                        && prev.msg_count > 0
                        && msg_count >= prev.msg_count
                        && prev.journal_entries < MAX_JOURNAL_ENTRIES_BEFORE_COMPACT
                        && session_prefix_sig(&session.messages[..prev.msg_count - 1])
                            == prev.prefix_sig
                        && (msg_count > prev.msg_count
                            || single_msg_sig(prev.msg_count - 1, &session.messages[prev.msg_count - 1])
                                != prev.last_msg_sig) =>
                {
                    let start = prev.msg_count - 1;
                    let tail_messages = (start..msg_count)
                        .map(|idx| (idx, session.messages[idx].clone()))
                        .collect();
                    let next_wm = SavedSessionWatermark::for_session_with_journal(
                        session,
                        prev.journal_entries + 1,
                    );
                    watermarks.insert(id.to_string(), next_wm);
                    desktop_state::SessionSaveOp::TailDelta {
                        title: session.title.clone(),
                        updated_at: session.updated_at,
                        tail_messages,
                    }
                }
                _ => {
                    watermarks.insert(
                        id.to_string(),
                        SavedSessionWatermark::for_session_with_journal(session, 0),
                    );
                    desktop_state::SessionSaveOp::Full(session.clone())
                }
            };
            sigs.insert(id.to_string(), sig);
            externalized.insert(id.to_string());
            Some(op)
        };

        let active_id = self.session.id.clone();
        if let Some(op) = classify(
            &active_id,
            &self.session,
            &mut self.last_saved_session_sigs,
            &mut self.last_saved_watermarks,
            &mut self.externalized_session_ids,
        ) {
            self.session_summaries.insert(
                active_id.clone(),
                desktop_state::SessionSummary::from_session(&self.session),
            );
            dirty_ops.insert(active_id.clone(), op);
        }

        for (id, session) in &self.session_history {
            if id == &active_id {
                continue;
            }
            if let Some(op) = classify(
                id,
                session,
                &mut self.last_saved_session_sigs,
                &mut self.last_saved_watermarks,
                &mut self.externalized_session_ids,
            ) {
                dirty_ops.insert(id.clone(), op);
            }
        }

        let removed_sessions = std::mem::take(&mut self.removed_session_ids);
        for id in &removed_sessions {
            if !self.session_history.contains_key(id) && id != &active_id {
                self.last_saved_session_sigs.remove(id);
                self.last_saved_watermarks.remove(id);
                self.externalized_session_ids.remove(id);
            }
        }
        let meta = self.desktop_meta_snapshot();
        (meta, dirty_ops, removed_sessions)
    }

    pub fn persist_active_session(&mut self) {
        if self.storage_read_failed {
            return;
        } // Never overwrite an unreadable history with a default document.
        let (meta, dirty_ops, removed_sessions) = self.build_save_delta_ops();
        if let Some(sql_store) = self.session_store.clone() {
            let active_snap = self.session.clone();
            let ws_key = self.workspace_dir.to_string_lossy().into_owned();
            let mut extra_dirty = Vec::new();
            for dirty_id in dirty_ops.keys() {
                if dirty_id != &active_snap.id {
                    if let Some(s) = self.session_history.get(dirty_id) {
                        extra_dirty.push(s.clone());
                    }
                }
            }
            let removed_for_db = removed_sessions.clone();
            let _ = self.runtime.spawn_blocking(move || {
                let _ = sql_store.upsert_session(&active_snap, &ws_key);
                for s in extra_dirty {
                    let _ = sql_store.upsert_session(&s, &ws_key);
                }
                for id in removed_for_db {
                    let _ = sql_store.delete_session(&id);
                }
            });
        }
        self.save_worker
            .enqueue_delta_ops(meta, dirty_ops, removed_sessions);
        self.storage_error = match self.save_worker.last_error() {
            Some(error) => format!("保存失败 / Save failed: {error}"),
            None => String::new(),
        };
    }

    pub fn persist_active_session_sync(&mut self) {
        if self.storage_read_failed {
            return;
        } // Never overwrite an unreadable history with a default document.
        let (meta, dirty_ops, removed_sessions) = self.build_save_delta_ops();
        if let Some(sql_store) = self.session_store.clone() {
            let ws_key = self.workspace_dir.to_string_lossy().into_owned();
            let _ = sql_store.upsert_session(&self.session, &ws_key);
            for dirty_id in dirty_ops.keys() {
                if dirty_id != &self.session.id {
                    if let Some(s) = self.session_history.get(dirty_id) {
                        let _ = sql_store.upsert_session(s, &ws_key);
                    }
                }
            }
            for id in &removed_sessions {
                let _ = sql_store.delete_session(id);
            }
        }
        self.storage_error = match self
            .save_worker
            .save_delta_ops_sync(meta, dirty_ops, removed_sessions)
        {
            Ok(()) => String::new(),
            Err(error) => format!("保存失败 / Save failed: {error}"),
        };
    }

    #[allow(dead_code)]
    pub(crate) fn desktop_snapshot(&self) -> SavedDesktop {
        let mut sessions = self.session_history.clone();
        sessions.insert(self.session.id.clone(), self.session.clone());
        SavedDesktop {
            sessions,
            task_states: self.task_states.clone(),
            active_id: self.session.id.clone(),
            drafts: self.drafts.clone(),
            draft_skills: self.draft_skills.clone(),
            draft_files: self.draft_files.clone(),
            draft_images: self.draft_images.clone(),
            plan_mode_sessions: self.plan_mode_sessions.clone(),
            expanded_tools: self.expanded_tools.clone(),
            preferences: self.preferences.clone(),
            automations: self.automations.clone(),
            automation_inbox: self.automation_inbox.clone(),
            automation_runs: self.automation_runs.clone(),
            project_overrides: self.project_overrides.clone(),
            approval_rules: self.approval_rules.clone(),
            project_approval_rules: self.project_approval_rules.clone(),
            lifecycle_hooks: self.lifecycle_hooks.clone(),
            disabled_skills: self.disabled_skills.clone(),
            usage_ledger: self.usage_ledger.clone(),
            agentconfig_configurations: self.agentconfig_configurations.clone(),
        }
    }
    pub fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| {
                let prev_err = this.storage_error.clone();
                this.persist_active_session();
                if this.storage_error != prev_err {
                    cx.notify();
                }
            });
        }));
    }
    pub(crate) fn clear_session_ephemeral_ui_caches(&self) {
        self.user_msg_height_cache.borrow_mut().clear();
        self.assistant_segment_cache.borrow_mut().clear();
        self.tool_output_scroll.borrow_mut().clear();
        self.reasoning_scroll_follow.borrow_mut().clear();
        self.workflow_scroll.borrow_mut().clear();
        self.workflow_card_focus.borrow_mut().clear();
        self.message_action_focus.borrow_mut().clear();
        self.reasoning_summary_rolls.borrow_mut().clear();
        *self.transcript_window_cache.borrow_mut() = None;
        *self.context_xray_cache.borrow_mut() = None;
    }

    pub fn new_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project_navigation_generation = self.project_navigation_generation.wrapping_add(1);
        self.capture_task_state();
        self.remember_scroll();
        push_nav_history(&mut self.nav_back_stack, &self.session.id);
        self.nav_forward_stack.clear();
        self.workflow_pane = None;
        let fresh = Session::new(desktop_state::new_id(), self.t().new_conversation);
        let prev = std::mem::replace(&mut self.session, fresh);
        self.session_summaries.insert(
            prev.id.clone(),
            desktop_state::SessionSummary::from_session(&prev),
        );
        self.session_history.insert(prev.id.clone(), prev);
        self.session_summaries.insert(
            self.session.id.clone(),
            desktop_state::SessionSummary::from_session(&self.session),
        );
        self.touch_session_lru(&self.session.id.clone());
        self.evict_cold_sessions();
        self.unread_completed_sessions.remove(&self.session.id);
        self.transcript_list = self.new_transcript_list(cx);
        self.scroll_pinned = true;
        self.transcript_visible_limit = workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
        self.transcript_window_anchor = None;
        self.clear_session_ephemeral_ui_caches();
        for entry in &mut self.conversations {
            entry.is_active = false;
        }
        self.conversations.insert(
            0,
            ConversationItem {
                id: self.session.id.clone(),
                title: self.session.title.clone(),
                is_active: true,
            },
        );
        self.restore_task_state();
        self.input_state.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        self.show_settings = false;
        self.selected_nav = "chat";
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    fn switch_to_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.session.id == id {
            return true;
        }
        if !self.ensure_session_loaded(id) {
            return false;
        }
        if !self.session_history.contains_key(id) {
            return false;
        }
        self.project_navigation_generation = self.project_navigation_generation.wrapping_add(1);
        self.capture_task_state();
        self.remember_scroll();
        if !swap_active_session(
            &mut self.session,
            &mut self.session_history,
            &mut self.session_summaries,
            id,
        ) {
            return false;
        }
        self.workflow_pane = None;
        self.touch_session_lru(id);
        self.evict_cold_sessions();
        self.unread_completed_sessions.remove(id);
        (self.transcript_list, self.scroll_pinned) = self
            .scroll_memory
            .remove(id)
            .unwrap_or_else(|| (self.new_transcript_list(cx), true));
        self.transcript_visible_limit = workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
        self.transcript_window_anchor = None;
        self.clear_session_ephemeral_ui_caches();
        for entry in &mut self.conversations {
            entry.is_active = entry.id == id;
        }
        let draft = self.drafts.get(id).cloned().unwrap_or_default();
        self.input_state.update(cx, |input, cx| {
            input.set_value(draft, window, cx);
            input.focus(window, cx);
        });
        self.show_settings = false;
        self.selected_nav = "chat";
        self.restore_task_state();
        self.persist_active_session();
        cx.notify();
        true
    }

    pub fn activate_conversation(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.id == id {
            return;
        }
        if !self.session_summaries.contains_key(id) && !self.session_history.contains_key(id) {
            return;
        }
        let previous = self.session.id.clone();
        if self.switch_to_session(id, window, cx) {
            push_nav_history(&mut self.nav_back_stack, &previous);
            self.nav_forward_stack.clear();
        }
    }

    pub fn navigate_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(target_id) = self.nav_back_stack.pop() {
            if target_id == self.session.id
                || (!self.session_summaries.contains_key(&target_id)
                    && !self.session_history.contains_key(&target_id))
            {
                continue;
            }
            let current = self.session.id.clone();
            if self.switch_to_session(&target_id, window, cx) {
                push_nav_history(&mut self.nav_forward_stack, &current);
            }
            break;
        }
    }

    pub fn navigate_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(target_id) = self.nav_forward_stack.pop() {
            if target_id == self.session.id
                || (!self.session_summaries.contains_key(&target_id)
                    && !self.session_history.contains_key(&target_id))
            {
                continue;
            }
            let current = self.session.id.clone();
            if self.switch_to_session(&target_id, window, cx) {
                push_nav_history(&mut self.nav_back_stack, &current);
            }
            break;
        }
    }

    pub fn fork_active_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active_id = self.session.id.clone();
        self.fork_conversation(&active_id, window, cx);
    }

    pub fn fork_conversation(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_session_executing(id) {
            return;
        }
        self.persist_active_session();
        if !self.ensure_session_loaded(id) {
            return;
        }
        let Some(source) = (if self.session.id == id {
            Some(self.session.clone())
        } else {
            self.session_history.get(id).cloned()
        }) else {
            return;
        };
        let new_id = desktop_state::new_id();
        let mut forked = source.fork(new_id.clone(), self.session.engine);
        let suffix = self.tr(" (分支)", " (Fork)");
        if !forked.title.ends_with(suffix) {
            forked.title = format!("{}{suffix}", forked.title);
        }
        if let Some(source_state) = self.task_states.get(id).cloned() {
            let mut cloned_state = source_state;
            cloned_state.error = None;
            cloned_state.queue_paused = false;
            self.task_states.insert(new_id.clone(), cloned_state);
        }
        self.session_summaries.insert(
            new_id.clone(),
            desktop_state::SessionSummary::from_session(&forked),
        );
        self.session_history.insert(new_id.clone(), forked.clone());
        self.conversations.insert(
            0,
            ConversationItem {
                id: new_id.clone(),
                title: forked.title.clone(),
                is_active: false,
            },
        );
        let previous = self.session.id.clone();
        if self.switch_to_session(&new_id, window, cx) {
            push_nav_history(&mut self.nav_back_stack, &previous);
            self.nav_forward_stack.clear();
            self.status_message = if self.language == Language::Chinese {
                format!("已创建分支会话：{}", forked.title)
            } else {
                format!("Forked conversation: {}", forked.title)
            };
            cx.emit(projects::ProjectEvent::RefreshTree);
            cx.notify();
        }
    }

    pub fn delete_conversation(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_session_executing(id) {
            return;
        }
        self.session_history.remove(id);
        self.session_summaries.remove(id);
        self.session_lru.retain(|entry| entry != id);
        self.removed_session_ids.insert(id.to_string());
        self.task_states.remove(id);
        self.drafts.remove(id);
        self.draft_skills.remove(id);
        self.draft_files.remove(id);
        self.draft_images.remove(id);
        self.plan_mode_sessions.remove(id);
        self.unread_completed_sessions.remove(id);
        self.session_always_approved_tools.remove(id);
        self.scroll_memory.remove(id);
        self.conversations.retain(|entry| entry.id != id);
        self.nav_back_stack.retain(|entry| entry != id);
        self.nav_forward_stack.retain(|entry| entry != id);

        if self.session.id == id {
            if let Some(next_id) = self.conversations.first().map(|entry| entry.id.clone()) {
                let _ = self.switch_to_session(&next_id, window, cx);
            } else {
                self.workflow_pane = None;
                self.session = Session::new(desktop_state::new_id(), self.t().new_conversation);
                self.session.set_engine(self.preferences.engine);
                self.session_history
                    .insert(self.session.id.clone(), self.session.clone());
                self.session_summaries.insert(
                    self.session.id.clone(),
                    desktop_state::SessionSummary::from_session(&self.session),
                );
                self.touch_session_lru(&self.session.id.clone());
                self.conversations.push(ConversationItem {
                    id: self.session.id.clone(),
                    title: self.session.title.clone(),
                    is_active: true,
                });
                self.transcript_list = self.new_transcript_list(cx);
                self.scroll_pinned = true;
                self.transcript_visible_limit = workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
                self.transcript_window_anchor = None;
                self.clear_session_ephemeral_ui_caches();
                self.restore_task_state();
                self.input_state.update(cx, |input, cx| {
                    input.clean(window, cx);
                    input.focus(window, cx);
                });
            }
        }
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }
    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings = false;
        self.selected_nav = "chat";
        if panels::review_uses_single_column(window.viewport_size().width) {
            self.workflow_pane = None;
        }
        self.input_state
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn active_draft_skills(&self) -> &[String] {
        self.draft_skills
            .get(&self.session.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn attach_draft_skill(
        &mut self,
        skill_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let skills = self
            .draft_skills
            .entry(self.session.id.clone())
            .or_default();
        if !skills.iter().any(|existing| existing == &skill_id) {
            skills.push(skill_id);
        }
        self.persist_active_session();
        self.focus_composer(window, cx);
    }

    pub(crate) fn detach_draft_skill(&mut self, skill_id: &str, cx: &mut Context<Self>) {
        if let Some(skills) = self.draft_skills.get_mut(&self.session.id) {
            skills.retain(|existing| existing != skill_id);
            if skills.is_empty() {
                self.draft_skills.remove(&self.session.id);
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn ensure_workspace_files_loaded(&mut self, cx: &mut Context<Self>) {
        if self.workspace_files_loaded || self.workspace_files_loading {
            return;
        }
        self.workspace_files_loading = true;
        let ws = self.workspace_dir.clone();
        let lsp_mgr = self.lsp_manager.clone();
        let probe = self.runtime.spawn(async move {
            let ws_files = ws.clone();
            let ws_syms = ws.clone();
            let files = workbench::mentions::collect_workspace_files(&ws_files, 2000);
            let mut symbols = workbench::mentions::collect_workspace_symbols(&ws_syms, 400);
            let servers = lsp_mgr
                .as_ref()
                .map(|m| m.available_servers())
                .unwrap_or_default();
            if let Some(mgr) = lsp_mgr.as_ref() {
                if let Ok(lsp_syms) = mgr.workspace_symbols("").await {
                    symbols = workbench::mentions::merge_lsp_symbols(symbols, &lsp_syms, "");
                }
            }
            (files, symbols, servers)
        });
        cx.spawn(async move |this, cx| {
            if let Ok((files, symbols, servers)) = probe.await {
                let _ = this.update(cx, |this, cx| {
                    this.workspace_files = files;
                    this.workspace_symbols = symbols;
                    this.lsp_servers = servers;
                    this.workspace_files_loaded = true;
                    this.workspace_files_loading = false;
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |this, _| {
                    this.workspace_files_loading = false;
                });
            }
        })
        .detach();
    }

    pub(crate) fn active_draft_files(&self) -> &[String] {
        self.draft_files
            .get(&self.session.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn attach_draft_skill_inline(&mut self, skill_id: String, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        let skills = self
            .draft_skills
            .entry(self.session.id.clone())
            .or_default();
        if !skills.iter().any(|existing| existing == &skill_id) {
            skills.push(skill_id);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn attach_draft_file(&mut self, path: String, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        let files = self.draft_files.entry(self.session.id.clone()).or_default();
        if !files.iter().any(|existing| existing == &path) {
            files.push(path);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn detach_draft_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(files) = self.draft_files.get_mut(&self.session.id) {
            files.retain(|existing| existing != path);
            if files.is_empty() {
                self.draft_files.remove(&self.session.id);
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn active_workspace_dir(&self) -> PathBuf {
        self.session.effective_workspace(&self.workspace_dir)
    }

    pub(crate) fn session_workspace_dir(&self, session_id: &str) -> PathBuf {
        self.session_ref(session_id)
            .map(|s| s.effective_workspace(&self.workspace_dir))
            .unwrap_or_else(|| self.workspace_dir.clone())
    }

    pub(crate) fn set_reasoning_effort(
        &mut self,
        effort: pi_agent_core::ReasoningEffort,
        cx: &mut Context<Self>,
    ) {
        self.preferences.reasoning_effort = effort;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn is_plan_mode_active(&self) -> bool {
        self.plan_mode_sessions.contains(&self.session.id)
    }

    pub(crate) fn set_plan_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled {
            self.plan_mode_sessions.insert(self.session.id.clone());
        } else {
            self.plan_mode_sessions.remove(&self.session.id);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn toggle_plan_mode(&mut self, cx: &mut Context<Self>) {
        let next = !self.is_plan_mode_active();
        self.set_plan_mode(next, cx);
    }

    pub(crate) fn approve_plan_and_execute(&mut self, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        self.plan_mode_sessions.remove(&self.session.id);
        self.persist_active_session();
        let prompt = self
            .tr(
                "请按照上面的计划开始执行。",
                "Approved. Please proceed to execute the plan above.",
            )
            .to_string();
        self.submit_prompt(prompt, cx);
    }

    pub(crate) fn active_draft_images(&self) -> &[pi_agent_core::ImageAttachment] {
        self.draft_images
            .get(&self.session.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn attach_image_bytes(
        &mut self,
        raw: &[u8],
        format: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_session_executing(&self.session.id) || raw.is_empty() {
            return false;
        }
        let Ok(processed) = pi_agent_core::tools::image_utils::process_encoded_image(
            raw,
            format,
            pi_agent_core::tools::image_utils::DEFAULT_MAX_IMAGE_EDGE,
            82,
        ) else {
            return false;
        };
        use base64::Engine as _;
        let data_base64 = base64::engine::general_purpose::STANDARD.encode(&processed.bytes);
        let attachment = pi_agent_core::ImageAttachment {
            mime_type: processed.mime_type,
            data_base64,
            width: Some(processed.width),
            height: Some(processed.height),
        };
        let list = self
            .draft_images
            .entry(self.session.id.clone())
            .or_default();
        if list.len() >= 6 {
            self.run_error = Some(
                self.tr(
                    "单条消息最多附加 6 张图片。",
                    "A maximum of 6 images can be attached per message.",
                )
                .into(),
            );
            cx.notify();
            return false;
        }
        list.push(attachment);
        self.persist_active_session();
        cx.notify();
        true
    }

    pub(crate) fn paste_image_from_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let mut attached = false;
        for entry in item.entries() {
            match entry {
                gpui::ClipboardEntry::Image(img) => {
                    if self.attach_image_bytes(&img.bytes, img.format.extension(), cx) {
                        attached = true;
                    }
                }
                gpui::ClipboardEntry::ExternalPaths(ext) => {
                    if self.attach_dropped_paths(ext.paths(), cx) {
                        attached = true;
                    }
                }
                gpui::ClipboardEntry::String(_) => {}
            }
        }
        if !attached && self.run_error.is_none() {
            self.status_message = self
                .tr(
                    "剪贴板中未检测到图片。",
                    "No image found in clipboard.",
                )
                .into();
            cx.notify();
        }
    }

    pub(crate) fn attach_dropped_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> bool {
        let ws = self.active_workspace_dir();
        let canonical_ws = fs::canonicalize(&ws).ok();
        let mut attached_any = false;
        for path in paths {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            let is_image = matches!(
                ext.as_deref(),
                Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tiff" | "tif")
            );
            if is_image {
                if let Ok(bytes) = fs::read(path) {
                    let fmt = ext.as_deref().unwrap_or("png");
                    if self.attach_image_bytes(&bytes, fmt, cx) {
                        attached_any = true;
                    }
                }
                continue;
            }
            if path.is_file() {
                if let Some(ws_root) = canonical_ws.as_ref() {
                    if let Ok(canon) = fs::canonicalize(path) {
                        if let Ok(rel) = canon.strip_prefix(ws_root) {
                            let rel_str = rel.to_string_lossy().replace('\\', "/");
                            self.attach_draft_file(rel_str, cx);
                            attached_any = true;
                        }
                    }
                }
            }
        }
        attached_any
    }

    pub(crate) fn detach_draft_image(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(images) = self.draft_images.get_mut(&self.session.id) {
            if idx < images.len() {
                images.remove(idx);
            }
            if images.is_empty() {
                self.draft_images.remove(&self.session.id);
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn new_worktree_conversation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new_id = desktop_state::new_id();
        match pi_agent_core::worktree::create_thread_worktree(&self.workspace_dir, &new_id) {
            Ok(info) => {
                let setup_note =
                    match pi_agent_core::worktree::run_worktree_setup_script(
                        &self.workspace_dir,
                        &info.path,
                    ) {
                        Ok(Some(_)) => {
                            self.tr("（已运行初始化脚本）", " (setup script complete)")
                        }
                        Ok(None) => "",
                        Err(err) => {
                            self.run_error = Some(err.to_string());
                            ""
                        }
                    };
                self.new_conversation(window, cx);
                self.session.worktree_path = Some(info.path.to_string_lossy().into_owned());
                self.session.worktree_branch = Some(info.branch.clone());
                self.session.base_branch = Some(info.base_branch);
                self.persist_active_session();
                self.status_message = if self.language == Language::Chinese {
                    format!("已创建 Worktree 隔离线程：{}{} ", info.branch, setup_note)
                } else {
                    format!("Created worktree thread: {}{}", info.branch, setup_note)
                };
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub(crate) fn merge_active_worktree(
        &mut self,
        strategy: pi_agent_core::worktree::WorktreeMergeStrategy,
        cx: &mut Context<Self>,
    ) {
        let (Some(wt_path), Some(wt_branch), Some(base_branch)) = (
            self.session.worktree_path.as_deref(),
            self.session.worktree_branch.as_deref(),
            self.session.base_branch.as_deref(),
        ) else {
            return;
        };
        let commit_msg = format!("feat: merge worktree {}", self.session.title);
        match pi_agent_core::worktree::merge_worktree_to_base(
            std::path::Path::new(wt_path),
            &self.workspace_dir,
            wt_branch,
            base_branch,
            strategy,
            Some(&commit_msg),
        ) {
            Ok(res) => {
                if !res.conflicts.is_empty() {
                    let conflict_prompt = format!(
                        "Merging worktree branch `{wt_branch}` into `{base_branch}` produced conflicts in:\n{}\n\nPlease inspect the conflict markers in the workspace and help resolve them.",
                        res.conflicts
                            .iter()
                            .map(|f| format!("- {f}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    );
                    self.run_error = Some(res.summary);
                    if !self.is_executing {
                        self.submit_prompt(conflict_prompt, cx);
                    }
                } else {
                    self.status_message = res.summary;
                    self.refresh_review(cx);
                }
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub(crate) fn apply_active_worktree(&mut self, cx: &mut Context<Self>) {
        self.merge_active_worktree(
            pi_agent_core::worktree::WorktreeMergeStrategy::ApplyPatch,
            cx,
        );
    }

    pub(crate) fn cleanup_active_worktree(&mut self, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        let Some(wt_path) = self.session.worktree_path.clone() else {
            return;
        };
        let branch = self.session.worktree_branch.clone();
        match pi_agent_core::worktree::remove_thread_worktree(
            &self.workspace_dir,
            std::path::Path::new(&wt_path),
            branch.as_deref(),
            true,
        ) {
            Ok(()) => {
                self.session.worktree_path = None;
                self.session.worktree_branch = None;
                self.session.base_branch = None;
                self.persist_active_session();
                self.status_message = self
                    .tr("已清理当前 Worktree。", "Cleaned up active worktree.")
                    .into();
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub(crate) fn commit_rename_conversation(&mut self, cx: &mut Context<Self>) {
        let Some(target_id) = self.renaming_session_id.take() else {
            return;
        };
        let next_title = self.rename_session_input.read(cx).value().trim().to_string();
        if !next_title.is_empty() {
            let _ = self.ensure_session_loaded(&target_id);
            if let Some(session) = self.session_mut(&target_id) {
                session.title = next_title.clone();
            }
            if let Some(summary) = self.session_summaries.get_mut(&target_id) {
                summary.title = next_title.clone();
            }
            if let Some(entry) = self
                .conversations
                .iter_mut()
                .find(|entry| entry.id == target_id)
            {
                entry.title = next_title;
            }
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
        }
        cx.notify();
    }

    pub(crate) fn start_rename_conversation(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_title = self
            .session_ref(id)
            .map(|s| s.title.clone())
            .unwrap_or_default();
        self.renaming_session_id = Some(id.to_string());
        self.rename_session_input.update(cx, |input, cx| {
            input.set_value(current_title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn toggle_pin_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.ensure_session_loaded(id) {
            return;
        }
        if let Some(session) = self.session_mut(id) {
            session.pinned = !session.pinned;
            let pinned = session.pinned;
            if let Some(summary) = self.session_summaries.get_mut(id) {
                summary.pinned = pinned;
            }
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
            cx.notify();
        }
    }

    pub(crate) fn toggle_archive_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.ensure_session_loaded(id) {
            return;
        }
        if let Some(session) = self.session_mut(id) {
            session.archived = !session.archived;
            let archived = session.archived;
            if let Some(summary) = self.session_summaries.get_mut(id) {
                summary.archived = archived;
            }
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
            cx.notify();
        }
    }

    pub(crate) fn toggle_project_collapse(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if !self.collapsed_projects.remove(&root) {
            self.collapsed_projects.insert(root);
        }
        cx.notify();
    }

    pub(crate) fn open_project_thread(
        &mut self,
        root: PathBuf,
        session_id: Option<String>,
        start_new: bool,
        start_worktree: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(projects::ProjectEvent::OpenProjectThread {
            root,
            session_id,
            start_new,
            start_worktree,
        });
    }

    pub(crate) fn set_sandbox_mode(&mut self, mode: pi_agent_core::SandboxMode, cx: &mut Context<Self>) {
        self.preferences.sandbox_mode = mode;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn set_sandbox_allow_network(&mut self, allow: bool, cx: &mut Context<Self>) {
        self.preferences.sandbox_allow_network = allow;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn set_sandbox_backend(
        &mut self,
        backend: pi_agent_core::SandboxBackend,
        cx: &mut Context<Self>,
    ) {
        self.preferences.sandbox_backend = backend;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn apply_sandbox_allowed_domains(&mut self, cx: &mut Context<Self>) {
        let raw = self.sandbox_domains_input.read(cx).value().to_string();
        let domains: Vec<String> = raw
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .collect();
        self.preferences.sandbox_allowed_domains = domains;
        self.settings_saved = true;
        self.settings_error.clear();
        self.persist_active_session();
        cx.notify();
    }

    pub fn start_devcontainer_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let Some(spec) = self
            .detected_devcontainer
            .clone()
            .or_else(|| pi_agent_core::discover_devcontainer(&ws))
        else {
            self.worktree_notice = self
                .tr(
                    "未检测到 .devcontainer/devcontainer.json",
                    "No .devcontainer/devcontainer.json found",
                )
                .into();
            cx.notify();
            return;
        };
        if self.devcontainer_busy {
            return;
        }
        self.detected_devcontainer = Some(spec.clone());
        self.devcontainer_busy = true;
        self.worktree_notice = self
            .tr("正在启动 DevContainer...", "Starting DevContainer...")
            .into();
        let task = self
            .runtime
            .spawn(async move { pi_agent_core::start_or_attach_devcontainer(&ws, &spec).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.devcontainer_busy = false;
                match res {
                    Ok(Ok(cfg)) => {
                        this.direct_remote_target_input
                            .update(cx, |i, cx| i.set_value(cfg.target.clone(), window, cx));
                        this.direct_remote_dir_input.update(cx, |i, cx| {
                            i.set_value(cfg.remote_workdir.clone(), window, cx)
                        });
                        this.preferences.direct_remote = cfg.clone();
                        this.persist_active_session();
                        this.worktree_notice = format!(
                            "DevContainer attached ({} -> {})",
                            cfg.target, cfg.remote_workdir
                        );
                    }
                    Ok(Err(err)) => this.worktree_notice = err.to_string(),
                    Err(err) => this.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn stop_devcontainer_action(&mut self, cx: &mut Context<Self>) {
        if self.devcontainer_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.devcontainer_busy = true;
        let task = self
            .runtime
            .spawn(async move { pi_agent_core::stop_devcontainer(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.devcontainer_busy = false;
                match res {
                    Ok(Ok(())) => {
                        if this.preferences.direct_remote.mode
                            == pi_agent_core::DirectRemoteMode::DockerExec
                            && this.preferences.direct_remote.target.starts_with("codex-devc-")
                        {
                            this.preferences.direct_remote.enabled = false;
                            this.persist_active_session();
                        }
                        this.worktree_notice = this
                            .tr("已停止并移除 DevContainer", "Stopped DevContainer")
                            .into();
                    }
                    Ok(Err(err)) => this.worktree_notice = err.to_string(),
                    Err(err) => this.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn toggle_message_pin(&mut self, msg_id: &str, cx: &mut Context<Self>) {
        let Some(msg) = self.session.messages.iter_mut().find(|m| m.id == msg_id) else {
            return;
        };
        msg.pinned = !msg.pinned;
        let pinned_now = msg.pinned;
        self.status_message = if pinned_now {
            self.tr(
                "📌 已固定此消息：/compact 时将原样保留",
                "📌 Message pinned: preserved verbatim across /compact",
            )
            .into()
        } else {
            self.tr("已取消消息固定", "Unpinned message").into()
        };
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn fork_from_message(
        &mut self,
        msg_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let Some(pos) = self.session.messages.iter().position(|m| m.id == msg_id) else {
            return;
        };
        self.persist_active_session();
        let new_id = desktop_state::new_id();
        let mut forked = self.session.fork(new_id.clone(), self.session.engine);
        forked.messages.truncate(pos + 1);
        forked.title = format!(
            "{} {}",
            self.session.title,
            self.tr("(节点分支)", "(Branch)")
        );
        self.session_summaries.insert(
            new_id.clone(),
            desktop_state::SessionSummary::from_session(&forked),
        );
        self.session_history.insert(new_id.clone(), forked.clone());
        self.conversations.insert(
            0,
            ConversationItem {
                id: new_id.clone(),
                title: forked.title,
                is_active: false,
            },
        );
        let _ = self.switch_to_session(&new_id, window, cx);
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    pub(crate) fn start_edit_user_message(
        &mut self,
        msg_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let Some(msg) = self.session.messages.iter().find(|m| m.id == msg_id).cloned() else {
            return;
        };
        self.editing_message_id = Some(msg.id);
        self.input_state.update(cx, |input, cx| {
            input.set_value(msg.content, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn open_command_palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_query.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn close_command_palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn palette_items(&self, cx: &App) -> Vec<command_palette::PaletteItem> {
        let query = self.palette_query.read(cx).value().to_string();
        let is_zh = self.language == Language::Chinese;
        let models: Vec<(String, String)> = self
            .provider_registry
            .enabled_models()
            .into_iter()
            .map(|m| {
                let src = self.provider_registry.source_label(&m.source);
                (m.key.clone(), format!("{} · {src}", m.display_name))
            })
            .collect();
        let mut loaded: HashMap<PathBuf, Vec<&Session>> = HashMap::new();
        let mut active_sessions: Vec<&Session> = self
            .session_history
            .values()
            .filter(|s| s.id != self.session.id)
            .collect();
        active_sessions.push(&self.session);
        loaded.insert(self.workspace_dir.clone(), active_sessions);
        command_palette::search_palette_items(
            &query,
            is_zh,
            &models,
            &self.review.branches,
            &self.project_tree_groups,
            &loaded,
        )
    }

    pub(crate) fn activate_selected_palette_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.palette_items(cx);
        if items.is_empty() {
            return;
        }
        let idx = self.palette_selected.min(items.len() - 1);
        let chosen = items[idx].clone();
        self.activate_palette_item(chosen, window, cx);
    }

    pub(crate) fn activate_palette_item(
        &mut self,
        item: command_palette::PaletteItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
        match item.kind {
            command_palette::PaletteItemKind::Action(act) => match act {
                command_palette::PaletteAction::NewTask => self.new_conversation(window, cx),
                command_palette::PaletteAction::NewWorktree => {
                    self.new_worktree_conversation(window, cx)
                }
                command_palette::PaletteAction::TogglePlanMode => self.toggle_plan_mode(cx),
                command_palette::PaletteAction::ToggleReview => self.toggle_review(window, cx),
                command_palette::PaletteAction::ToggleTerminal => self.toggle_terminal(cx),
                command_palette::PaletteAction::OpenSettings => {
                    self.show_settings = true;
                    cx.notify();
                }
                command_palette::PaletteAction::CompactSession => {
                    self.compact_active_session(None, cx)
                }
                command_palette::PaletteAction::PopoutDiff => {
                    popout_window::open_popout_diff(self.active_workspace_dir(), self.language, cx);
                }
                command_palette::PaletteAction::PopoutThread => {
                    popout_window::open_popout_thread(
                        self.session.title.clone(),
                        self.session.messages.clone(),
                        self.language,
                        cx,
                    );
                }
                command_palette::PaletteAction::OpenInIde => {
                    let targets = open_external::detect_available_targets();
                    if let Some(target) = targets.first().copied() {
                        if let Err(err) =
                            open_external::open_workspace_in(target, &self.active_workspace_dir())
                        {
                            self.run_error = Some(err.to_string());
                        }
                    }
                    cx.notify();
                }
                command_palette::PaletteAction::OpenInNewWindow => {
                    let ws = self.active_workspace_dir();
                    if let Ok(exe) = std::env::current_exe() {
                        if let Err(err) = std::process::Command::new(exe)
                            .arg("--new-window")
                            .arg("--workspace")
                            .arg(&ws)
                            .spawn()
                        {
                            self.run_error = Some(err.to_string());
                        } else {
                            self.status_message = if self.language == Language::Chinese {
                                format!("已在新窗口打开工作区：{}", ws.display())
                            } else {
                                format!("Opened workspace in new window: {}", ws.display())
                            };
                        }
                    }
                    cx.notify();
                }
                command_palette::PaletteAction::SetSandbox(mode) => {
                    self.set_sandbox_mode(mode, cx)
                }
                command_palette::PaletteAction::SetReasoning(effort) => {
                    self.set_reasoning_effort(effort, cx)
                }
            },
            command_palette::PaletteItemKind::Model { key } => {
                self.select_managed_model(&key, window, cx);
            }
            command_palette::PaletteItemKind::Branch { name } => {
                self.switch_review_branch(name, cx);
            }
            command_palette::PaletteItemKind::Thread { root, session_id } => {
                self.open_project_thread(root, Some(session_id), false, false, cx);
            }
        }
        self.focus_composer(window, cx);
    }

    pub(crate) fn open_inbox_item(
        &mut self,
        inbox_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self.automation_inbox.iter().position(|i| i.id == inbox_id) else {
            return;
        };
        self.automation_inbox[pos].unread = false;
        let session_id = self.automation_inbox[pos].session_id.clone();
        self.persist_active_session();
        self.activate_conversation(&session_id, window, cx);
    }

    pub(crate) fn apply_inbox_worktree(&mut self, inbox_id: &str, cx: &mut Context<Self>) {
        let Some(item) = self.automation_inbox.iter().find(|i| i.id == inbox_id).cloned() else {
            return;
        };
        let (Some(wt_path), Some(base_branch)) = (item.worktree_path, item.base_branch) else {
            return;
        };
        match pi_agent_core::worktree::apply_worktree_to_base(
            std::path::Path::new(&wt_path),
            &self.workspace_dir,
            &base_branch,
        ) {
            Ok(res) => {
                self.status_message = if self.language == Language::Chinese {
                    format!(
                        "已应用自动化结果（{} 个文件）到 {base_branch}",
                        res.applied_files
                    )
                } else {
                    format!(
                        "Applied automation ({} file(s)) to {base_branch}",
                        res.applied_files
                    )
                };
                self.refresh_review(cx);
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub(crate) fn archive_inbox_item(&mut self, inbox_id: &str, cx: &mut Context<Self>) {
        if let Some(item) = self.automation_inbox.iter_mut().find(|i| i.id == inbox_id) {
            item.archived = true;
            item.unread = false;
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn mark_all_inbox_read(&mut self, cx: &mut Context<Self>) {
        if mark_all_inbox_items_read(&mut self.automation_inbox) > 0 {
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn archive_read_inbox_items(&mut self, cx: &mut Context<Self>) {
        if archive_read_inbox_items_vec(&mut self.automation_inbox) > 0 {
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn run_automation_now(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(idx) = self.automations.iter().position(|j| j.id == id) {
            self.trigger_automation_job(idx, cx);
        }
    }

    fn trigger_automation_job(&mut self, index: usize, cx: &mut Context<Self>) {
        self.trigger_automation_job_with_context(index, None, cx);
    }

    fn trigger_automation_job_with_context(
        &mut self,
        index: usize,
        extra_context: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self.automations.get(index).cloned() else {
            return;
        };
        if self.active_runs.values().any(|r| {
            r.automation_source
                .as_ref()
                .is_some_and(|(aid, _)| aid == &job.id)
        }) {
            return;
        }
        let now = desktop_state::now();
        self.automations[index].next_run = job.next_run_after(now);

        let pr_from_ctx = extra_context.as_deref().and_then(|ctx| {
            let start = ctx.find("[PR_NUMBER:")? + "[PR_NUMBER:".len();
            let end = ctx[start..].find(']')? + start;
            ctx[start..end].trim().parse::<u64>().ok()
        });
        let full_prompt = match extra_context {
            Some(ctx) if !ctx.trim().is_empty() => format!("{}\n\n[Triggered Event Context]:\n{}", job.prompt, ctx),
            _ => job.prompt.clone(),
        };

        let existing_reuse_id = if job.reuse_thread {
            job.reuse_thread_id
                .as_ref()
                .filter(|sid| self.session_ref(sid).is_some())
                .cloned()
        } else {
            None
        };

        let target_id = if let Some(reuse_id) = existing_reuse_id {
            if let Some(s) = self.session_mut(&reuse_id) {
                if s.messages.len() > 24 {
                    let _ = pi_agent_core::compact::compact_conversation(
                        &mut s.messages,
                        &pi_agent_core::compact::ManualCompactOptions::default(),
                    );
                }
            }
            reuse_id
        } else {
            let new_id = desktop_state::new_id();
            let mut session = Session::new(new_id.clone(), format!("[Auto] {}", job.name));
            session.set_engine(self.preferences.engine);
            if job.use_worktree && pi_agent_core::worktree::is_git_repo(&self.workspace_dir) {
                let wt_res = if let Some(pr_num) = pr_from_ctx {
                    github::checkout_pr_into_worktree(&self.workspace_dir, pr_num, &job.trigger_filter)
                } else {
                    pi_agent_core::worktree::create_thread_worktree(&self.workspace_dir, &new_id)
                };
                if let Ok(info) = wt_res {
                    let _ = pi_agent_core::worktree::run_worktree_setup_script(
                        &self.workspace_dir,
                        &info.path,
                    );
                    session.worktree_path = Some(info.path.to_string_lossy().into_owned());
                    session.worktree_branch = Some(info.branch);
                    session.base_branch = Some(info.base_branch);
                }
            }
            self.session_summaries.insert(
                new_id.clone(),
                desktop_state::SessionSummary::from_session(&session),
            );
            self.session_history.insert(new_id.clone(), session);
            self.conversations.insert(
                0,
                ConversationItem {
                    id: new_id.clone(),
                    title: format!("[Auto] {}", job.name),
                    is_active: false,
                },
            );
            if job.reuse_thread {
                self.automations[index].reuse_thread_id = Some(new_id.clone());
            }
            new_id
        };

        self.submit_prompt_for_session(
            target_id.clone(),
            full_prompt,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            cx,
        );
        if let Some(run) = self.active_runs.get_mut(&target_id) {
            run.automation_source = Some((job.id, job.name));
        }
        self.automation_run_starts.insert(target_id, now);
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    pub(crate) fn skill_display_name(&self, skill_id: &str) -> String {
        let is_zh = self.language == Language::Chinese;
        match self.skill_registry.get(skill_id) {
            Some(skill) => skill.localized_name(is_zh).to_string(),
            None => skill_id.to_string(),
        }
    }

    pub fn toggle_voice_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice_input.is_active() {
            self.voice_status = voice_input::VoiceStatus::Transcribing;
            self.voice_input.stop();
            cx.notify();
            return;
        }

        self.voice_prefix = Some(self.input_state.read(cx).value().to_string());
        match self.voice_input.start() {
            Ok(()) => {
                self.voice_status = voice_input::VoiceStatus::Recording;
                self.status_message = self
                    .tr(
                        "正在录音，点击麦克风停止",
                        "Recording; click the microphone to stop",
                    )
                    .into();
                self.poll_voice_events(window, cx);
            }
            Err(error) => {
                self.voice_prefix = None;
                self.voice_status = voice_input::VoiceStatus::Error(error.to_string());
                self.status_message = error.to_string();
            }
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn poll_voice_events(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let controller = self.voice_input.clone();
        cx.spawn(async move |this, cx| loop {
            tokio::time::sleep(Duration::from_millis(60)).await;
            let events = controller.drain_events();
            let finished = events
                .iter()
                .any(|event| matches!(event, voice_input::VoiceEvent::Finished));
            if this
                .update_in(cx, |this, window, cx| {
                    for event in events {
                        this.apply_voice_event(event, window, cx);
                    }
                    cx.notify();
                })
                .is_err()
            {
                controller.stop();
                break;
            }
            // Finished is published after the worker has released the active
            // flag. Waiting for the event itself avoids a small race where the
            // poller observes `active == false` before the final event is queued.
            if finished {
                break;
            }
        })
        .detach();
    }

    fn apply_voice_event(
        &mut self,
        event: voice_input::VoiceEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            voice_input::VoiceEvent::Transcript { text, .. } => {
                let prefix = self.voice_prefix.as_deref().unwrap_or_default();
                let composed = voice_input::compose_transcript(prefix, &text);
                self.input_state.update(cx, |input, cx| {
                    input.replace_all(composed.clone(), window, cx);
                    let end = composed.len();
                    input.set_selected_range(end..end, cx);
                });
                self.drafts.insert(self.session.id.clone(), composed);
                self.persist_active_session();
                self.voice_status = voice_input::VoiceStatus::Transcribing;
                self.focus_composer(window, cx);
            }
            voice_input::VoiceEvent::Error(error) => {
                self.voice_status = voice_input::VoiceStatus::Error(error.clone());
                self.status_message = error;
            }
            voice_input::VoiceEvent::Finished => {
                if !matches!(self.voice_status, voice_input::VoiceStatus::Error(_)) {
                    self.voice_status = voice_input::VoiceStatus::Idle;
                    self.status_message.clear();
                }
                self.voice_prefix = None;
            }
        }
    }
    fn remember_scroll(&mut self) {
        // Renderer-local only: never serialize reading position into chat data.
        if self.scroll_memory.len() >= 200 {
            if let Some(key) = self.scroll_memory.keys().next().cloned() {
                self.scroll_memory.remove(&key);
            }
        }
        self.scroll_memory.insert(
            self.session.id.clone(),
            (self.transcript_list.clone(), self.scroll_pinned),
        );
    }
    pub fn save_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editing_provider = self.settings_section == settings::Section::Providers;
        let base = self.settings_base_input.read(cx).value().trim().to_string();
        let model = self
            .settings_model_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.settings_saved = false;
        if editing_provider && (!desktop_state::validate_endpoint(&base) || model.is_empty()) {
            self.settings_error = self
                .tr(
                    "请输入有效 HTTP(S) 地址和模型名称",
                    "Enter a valid HTTP(S) URL and model name",
                )
                .into();
            cx.notify();
            return;
        }
        if editing_provider {
            self.api_base = base.clone();
            self.model_identifier = model.clone();
            let key = self.settings_key_input.read(cx).unmask_value().to_string();
            if !key.trim().is_empty() {
                self.api_key = key;
                let _ = pi_agent_core::auth::CredentialStore::new(
                    pi_agent_core::auth::CredentialStore::default_path(),
                )
                .remove_api_key();
            }
            self.settings_key_input.update(cx, |input, cx| {
                // Clear the credential without emitting a user edit that cancels save feedback.
                input.set_value("", window, cx);
            });
        }
        self.preferences = desktop_state::Preferences {
            api_base: Some(self.api_base.clone()),
            allow_environment_credentials: self.preferences.allow_environment_credentials,
            model: self.model_identifier.clone(),
            language: self.language,
            theme: self.theme_preference,
            reduced_motion: self.preferences.reduced_motion,
            settings_section: Some(self.settings_section.key().into()),
            ui_font_size_px: self.preferences.ui_font_size_px,
            engine: self.session.engine,
            policy_profile: self.preferences.policy_profile,
            auth_provider: self.preferences.auth_provider,
            codex_import_prompt_dismissed: self.preferences.codex_import_prompt_dismissed,
            desktop_control_enabled: self.preferences.desktop_control_enabled,
            mcp_servers: self.preferences.mcp_servers.clone(),
            reasoning_effort: self.preferences.reasoning_effort,
            desktop_notifications_enabled: self.preferences.desktop_notifications_enabled,
            sandbox_mode: self.preferences.sandbox_mode,
            sandbox_allow_network: self.preferences.sandbox_allow_network,
            web_search_enabled: self.preferences.web_search_enabled,
            auto_compact_enabled: self.preferences.auto_compact_enabled,
            proxy: self.preferences.proxy.clone(),
            gist_sync: self.preferences.gist_sync.clone(),
            installed_plugins: self.preferences.installed_plugins.clone(),
            remote_sandbox: self.preferences.remote_sandbox.clone(),
            update_repo: self.preferences.update_repo.clone(),
            auto_check_updates: self.preferences.auto_check_updates,
            voice_cli_path: self.preferences.voice_cli_path.clone(),
            voice_model_path: self.preferences.voice_model_path.clone(),
            voice_language: self.preferences.voice_language.clone(),
            tts_on_completion: self.preferences.tts_on_completion,
            keybinding_overrides: self.preferences.keybinding_overrides.clone(),
            direct_remote: self.preferences.direct_remote.clone(),
            saved_terminal_actions: self.preferences.saved_terminal_actions.clone(),
            prompt_history: self.preferences.prompt_history.clone(),
            browser_cdp_url: self.preferences.browser_cdp_url.clone(),
            vim_composer_mode: self.preferences.vim_composer_mode,
            ..self.preferences.clone()
        };
        self.persist_active_session();
        self.settings_error = self.storage_error.clone();
        self.settings_saved = !self.storage_read_failed && self.storage_error.is_empty();
        cx.notify();
    }
    pub fn change_language(
        &mut self,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.language = language;
        self.preferences.language = language;
        let theme = self.theme_preference;
        let theme_labels = settings::settings_choices(settings::theme_labels(language));
        for state in [&self.settings_appearance_theme, &self.settings_footer_theme] {
            state.update(cx, |state, cx| {
                state.set_items(theme_labels.clone(), window, cx);
                state.set_selected_index(
                    Some(IndexPath::new(settings::theme_index(theme))),
                    window,
                    cx,
                );
            });
        }
        let language_index = if language == Language::Chinese { 0 } else { 1 };
        self.settings_engine.update(cx, |state, cx| {
            state.set_items(
                settings::settings_choices(settings::engine_labels(language)),
                window,
                cx,
            );
            state.set_selected_index(
                Some(IndexPath::new(settings::engine_index(self.session.engine))),
                window,
                cx,
            );
        });
        self.settings_auth_provider.update(cx, |state, cx| {
            state.set_items(
                settings::settings_choices(settings::auth_provider_labels(language)),
                window,
                cx,
            );
            state.set_selected_index(
                Some(IndexPath::new(settings::auth_provider_index(
                    self.preferences.auth_provider,
                ))),
                window,
                cx,
            );
        });
        let oauth_add_idx = self.account_oauth_provider.read(cx).selected_index(cx);
        self.account_oauth_provider.update(cx, |state, cx| {
            state.set_items(
                settings::settings_choices(settings::oauth_only_provider_labels(language)),
                window,
                cx,
            );
            state.set_selected_index(oauth_add_idx.or(Some(IndexPath::new(0))), window, cx);
        });
        for state in [
            &self.settings_general_language,
            &self.settings_footer_language,
        ] {
            state.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::new(language_index)), window, cx);
            });
        }
        self.settings_saved = false;
        self.sync_all_input_placeholders(language, window, cx);
        self.settings_saved = true;
        self.settings_error.clear();
        self.persist_active_session();
        cx.notify();
    }

    fn sync_all_input_placeholders(
        &self,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = language.text();
        let composer_ph = t.input_placeholder_for(&self.identity);
        for (field, ph) in [
            (&self.input_state, composer_ph.as_str()),
            (&self.prompt_body_input, t.ph_prompt_body),
            (&self.subagent_prompt_input, t.ph_subagent_prompt),
            (&self.preview_edit_input, t.ph_preview_edit),
            (&self.split_composer_input, t.ph_split_composer),
            (&self.pr_body_input, t.ph_pr_body),
        ] {
            field.update(cx, |ta, cx| ta.set_placeholder(ph, window, cx));
        }

        for (field, ph) in [
            (&self.settings_key_input, t.api_key_placeholder),
            (&self.channel_key_input, t.api_key_placeholder),
            (&self.account_label_input, t.ph_account_label),
            (&self.channel_name_input, t.ph_channel_name),
            (&self.channel_models_input, t.ph_channel_models),
            (&self.model_search_input, t.ph_model_search),
            (&self.custom_model_input, t.ph_custom_model),
            (&self.terminal_input, t.ph_terminal_cmd),
            (&self.review_search, t.ph_review_search),
            (&self.search_input, t.ph_search_tasks),
            (&self.shortcut_search_input, t.ph_search_shortcuts),
            (&self.review_comment_input, t.ph_review_comment),
            (&self.review_commit_input, t.ph_review_commit),
            (&self.review_pr_title_input, t.ph_review_pr_title),
            (&self.palette_query, t.ph_palette_query),
            (&self.user_question_input, t.ph_user_question),
            (&self.gist_id_input, t.ph_gist_id),
            (&self.gist_passphrase_input, t.ph_gist_passphrase),
            (&self.gist_token_input, t.ph_gist_token),
            (&self.remote_repo_input, t.ph_remote_repo),
            (&self.update_repo_input, t.ph_update_repo),
            (&self.extra_repo_input, t.ph_extra_repo),
            (&self.doc_slug_input, t.ph_doc_slug),
            (&self.ws_search_query_input, t.ph_ws_search_query),
            (&self.ws_search_path_input, t.ph_ws_search_path),
            (&self.prompt_name_input, t.ph_prompt_name),
            (&self.prompt_desc_input, t.ph_prompt_desc),
            (&self.subagent_name_input, t.ph_subagent_name),
            (&self.subagent_desc_input, t.ph_subagent_desc),
            (&self.subagent_tools_input, t.ph_subagent_tools),
            (&self.stash_msg_input, t.ph_stash_msg),
            (&self.clone_repo_input, t.ph_clone_repo),
            (&self.shortcut_key_input, t.ph_shortcut_key),
            (&self.direct_remote_target_input, t.ph_direct_remote_target),
            (&self.direct_remote_key_input, t.ph_direct_remote_key),
            (&self.side_chat_input, t.ph_side_chat),
            (&self.terminal_action_label_input, t.ph_terminal_action_label),
            (&self.terminal_action_cmd_input, t.ph_terminal_action_cmd),
            (&self.mcp_registry_search_input, t.ph_mcp_registry_search),
            (&self.marketplace_repo_input, t.market_repo_placeholder),
            (&self.marketplace_search_input, t.market_search_placeholder),
            (&self.gh_review_body_input, t.ph_gh_review_body),
            (&self.codex_marketplace_url_input, t.ph_codex_marketplace_url),
            (&self.memory_title_input, t.ph_memory_title),
            (&self.memory_content_input, t.ph_memory_content),
            (&self.personality_note_input, t.ph_personality_note),
            (&self.thread_find_input, t.ph_thread_find),
            (&self.git_hook_cmd_input, t.ph_git_hook_cmd),
            (&self.tag_input, t.ph_tag_name),
            (&self.preview_pin_note_input, t.ph_preview_pin_note),
            (&self.pr_title_input, t.ph_pr_title),
            (&self.budget_daily_input, t.ph_budget_unlimited),
            (&self.budget_session_input, t.ph_budget_unlimited),
            (&self.budget_auto_input, t.ph_budget_unlimited),
            (&self.route_subagent_input, t.ph_route_subagent),
            (&self.route_compact_input, t.ph_route_compact),
            (&self.route_summary_input, t.ph_route_summary),
            (&self.mcp_inspector_tool_input, t.ph_mcp_inspector_tool),
            (&self.mcp_secret_env_key_input, t.ph_mcp_secret_env),
            (&self.mcp_secret_name_input, t.ph_mcp_secret_name),
            (&self.mcp_command_or_url_input, t.ph_mcp_command_or_url),
            (&self.hook_name_input, t.ph_hook_name),
            (&self.skill_search_input, t.skills_search_placeholder),
            (&self.skill_slug_input, t.skills_editor_slug_placeholder),
            (&self.skill_name_input, t.skills_editor_name_placeholder),
            (&self.skill_name_en_input, t.skills_editor_name_en_placeholder),
            (&self.skill_desc_input, t.skills_editor_desc_placeholder),
            (&self.skill_desc_en_input, t.skills_editor_desc_en_placeholder),
            (&self.skill_github_input, t.skills_github_placeholder),
            (&self.skill_record_name_input, t.skills_record_name_placeholder),
            (&self.skill_record_desc_input, t.skills_record_desc_placeholder),
        ] {
            field.update(cx, |input, cx| input.set_placeholder(ph, window, cx));
        }
    }

    pub fn change_engine(&mut self, value: &SharedString, cx: &mut Context<Self>) {
        if !settings::engine_switch_available() {
            return;
        }
        if self.is_executing {
            self.settings_error = self
                .tr(
                    "当前会话正在运行，完成或停止后再切换引擎。",
                    "Finish or stop the active turn before switching engines.",
                )
                .into();
            cx.notify();
            return;
        }
        let engine = if value.as_ref() == "Pi 自由模式" || value.as_ref() == "Pi native" {
            pi_agent_core::EngineKind::PiNative
        } else {
            pi_agent_core::EngineKind::CodexCompatible
        };
        if self.session.engine == engine {
            return;
        }
        self.persist_active_session();
        self.remember_scroll();
        let fork = self.session.fork(
            format!("{}-{}", self.session.id, desktop_state::new_id()),
            engine,
        );
        self.session_summaries.insert(
            fork.id.clone(),
            desktop_state::SessionSummary::from_session(&fork),
        );
        self.session_history.insert(fork.id.clone(), fork.clone());
        self.session = fork;
        for entry in &mut self.conversations {
            entry.is_active = false;
        }
        self.conversations.insert(
            0,
            ConversationItem {
                id: self.session.id.clone(),
                title: self.session.title.clone(),
                is_active: true,
            },
        );
        self.transcript_list = self.new_transcript_list(cx);
        self.scroll_pinned = true;
        self.restore_task_state();
        self.preferences.engine = engine;
        self.preferences.policy_profile = match engine {
            pi_agent_core::EngineKind::CodexCompatible => pi_agent_core::PolicyProfile::CodexStrict,
            pi_agent_core::EngineKind::PiNative => pi_agent_core::PolicyProfile::PiBalanced,
        };
        self.settings_saved = false;
        self.settings_error.clear();
        self.persist_active_session();
        cx.notify();
    }

    pub fn change_auth_provider(&mut self, value: &SharedString, cx: &mut Context<Self>) {
        let provider = match value.as_ref() {
            "ChatGPT OAuth" => Some(pi_agent_core::auth::AuthProvider::ChatGpt),
            "DeepSeek OAuth" => Some(pi_agent_core::auth::AuthProvider::DeepSeek),
            settings::ACCOUNT_OAUTH_LABEL => Some(pi_agent_core::auth::AuthProvider::Provider),
            "Native OAuth" => Some(pi_agent_core::auth::AuthProvider::Pi),
            "自定义 OAuth" | "Custom OAuth" => Some(pi_agent_core::auth::AuthProvider::Custom),
            _ => None,
        };
        self.preferences.auth_provider = provider;
        self.settings_saved = false;
        self.settings_error.clear();
        cx.notify();
    }

    pub fn start_oauth_login(&mut self, cx: &mut Context<Self>) {
        let provider = self
            .selected_oauth_provider_for_add(cx)
            .or(self.preferences.auth_provider);
        let Some(provider) = provider else {
            self.settings_error = self
                .tr("请先选择 OAuth 提供方。", "Select an OAuth provider first.")
                .into();
            cx.notify();
            return;
        };
        let label_hint = self.account_label_input.read(cx).value().trim().to_string();
        if provider == pi_agent_core::auth::AuthProvider::Provider {
            self.start_provider_oauth_login(label_hint, cx);
            return;
        }
        let listener = match pi_agent_core::auth::OAuthCallbackListener::bind_sync() {
            Ok(listener) => listener,
            Err(error) => {
                self.settings_error = format!("OAuth callback unavailable: {error:#}");
                cx.notify();
                return;
            }
        };
        let config = match pi_agent_core::auth::OAuthProviderConfig::from_environment(provider) {
            Ok(config) => config,
            Err(error) => {
                self.settings_error = format!(
                    "{}: {error:#}",
                    self.tr(
                        "OAuth 提供方未配置官方端点",
                        "Official OAuth endpoints are not configured",
                    )
                );
                cx.notify();
                return;
            }
        };
        let flow = match pi_agent_core::auth::begin_pkce(&config, listener.redirect_uri()) {
            Ok(flow) => flow,
            Err(error) => {
                self.settings_error = format!("OAuth flow unavailable: {error:#}");
                cx.notify();
                return;
            }
        };
        if let Err(error) = crate::execution::open_external_url(flow.authorization_url.as_str()) {
            self.settings_error = format!(
                "{}: {error:#}",
                self.tr("无法打开登录页", "Could not open login page")
            );
            cx.notify();
            return;
        }
        self.settings_error = self
            .tr(
                "已打开浏览器，等待 OAuth 回调……",
                "Browser opened; waiting for the OAuth callback…",
            )
            .into();
        let store = pi_agent_core::auth::CredentialStore::new(
            pi_agent_core::auth::CredentialStore::default_path(),
        );
        let worker = self.runtime.spawn(async move {
            let code = listener.wait(&flow.state).await?;
            let token =
                pi_agent_core::auth::exchange_code(&reqwest::Client::new(), &config, &flow, &code)
                    .await?;
            let account_id = format!(
                "acct-{}-{}",
                provider.as_str(),
                pi_agent_core::auth::random_id_for_tests()
            );
            let cred = pi_agent_core::auth::AccountCredential::from_oauth_token(
                account_id.clone(),
                token.clone(),
            );
            let id_info = cred
                .id_token
                .as_deref()
                .map(pi_agent_core::auth::extract_jwt_profile)
                .unwrap_or_else(|| pi_agent_core::auth::extract_jwt_profile(&cred.access_token));
            store.save(token.clone().into())?;
            store.save_account_token(cred.clone())?;
            Ok::<_, anyhow::Error>((provider, account_id, cred, id_info))
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok((provider, account_id, cred, id_info))) => {
                        let (base_url, wire_api) =
                            pi_agent_core::provider_registry::default_endpoint_for_provider(
                                provider,
                            );
                        let label = if !label_hint.is_empty() {
                            label_hint
                        } else if let Some(ref email) = id_info.email {
                            email.clone()
                        } else {
                            let n = this
                                .provider_registry
                                .accounts
                                .iter()
                                .filter(|a| a.provider == provider)
                                .count()
                                + 1;
                            format!("{} #{n}", settings::provider_display_name(provider))
                        };
                        this.provider_registry.add_account(
                            pi_agent_core::provider_registry::AccountProfile {
                                id: account_id,
                                provider,
                                label,
                                email: id_info.email,
                                plan: id_info.plan,
                                account_id: cred.account_id,
                                base_url: base_url.to_string(),
                                wire_api,
                                enabled: true,
                                is_default: this
                                    .provider_registry
                                    .accounts
                                    .iter()
                                    .all(|a| a.provider != provider),
                                created_at: desktop_state::now(),
                            },
                        );
                        let _ = this.provider_registry_store.save(&this.provider_registry);
                        this.preferences.auth_provider = Some(provider);
                        this.api_key = cred.access_token;
                        this.show_onboard_banner = false;
                        this.settings_error.clear();
                        this.settings_saved = true;
                        this.status_message =
                            this.tr("OAuth 账户已添加", "OAuth account added").into();
                        this.persist_active_session();
                    }
                    Ok(Err(error)) => {
                        this.settings_error = format!("OAuth login failed: {error:#}");
                    }
                    Err(error) => {
                        this.settings_error = format!("OAuth login task failed: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start_provider_oauth_login(&mut self, label_hint: String, cx: &mut Context<Self>) {
        self.settings_error = self
            .tr("正在初始化提供方登录……", "Starting the provider login…")
            .into();
        let worker = self.runtime.spawn(async move {
            let client = reqwest::Client::new();
            let flow = pi_agent_core::auth::ProviderOAuthFlow::begin(&client, "provider").await?;
            crate::execution::open_external_url(flow.authorization_url.as_str())?;
            let token = flow.wait_ready(&client, "provider").await?;
            let store = pi_agent_core::auth::CredentialStore::new(
                pi_agent_core::auth::CredentialStore::default_path(),
            );
            let account_id = format!("acct-provider-{}", pi_agent_core::auth::random_id_for_tests());
            let cred = pi_agent_core::auth::AccountCredential::from_oauth_token(
                account_id.clone(),
                token.clone(),
            );
            store.save(token.into())?;
            store.save_account_token(cred)?;
            Ok::<_, anyhow::Error>(account_id)
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(account_id)) => {
                        let (base_url, wire_api) =
                            pi_agent_core::provider_registry::default_endpoint_for_provider(
                                pi_agent_core::auth::AuthProvider::Provider,
                            );
                        let label = if !label_hint.is_empty() {
                            label_hint
                        } else {
                            let n = this
                                .provider_registry
                                .accounts
                                .iter()
                                .filter(|a| a.provider == pi_agent_core::auth::AuthProvider::Provider)
                                .count()
                                + 1;
                            format!("Provider #{n}")
                        };
                        this.provider_registry.add_account(
                            pi_agent_core::provider_registry::AccountProfile {
                                id: account_id,
                                provider: pi_agent_core::auth::AuthProvider::Provider,
                                label,
                                email: None,
                                plan: None,
                                account_id: None,
                                base_url: base_url.to_string(),
                                wire_api,
                                enabled: true,
                                is_default: false,
                                created_at: desktop_state::now(),
                            },
                        );
                        let _ = this.provider_registry_store.save(&this.provider_registry);
                        this.settings_error.clear();
                        this.status_message = this.tr(
                            "账户授权成功。模型调用仍需 GLM Coding Plan API Key。",
                            "Account authorized. Model requests still need a GLM Coding Plan API key.",
                        ).into();
                    }
                    Ok(Err(error)) => {
                        this.settings_error = format!("OAuth login failed: {error:#}");
                    }
                    Err(error) => {
                        this.settings_error = format!("OAuth login task failed: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn change_theme(
        &mut self,
        value: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let labels = settings::theme_labels(self.language);
        let Some(index) = labels.iter().position(|label| label == value) else {
            return;
        };
        self.theme_preference = [
            ThemePreference::Light,
            ThemePreference::Dark,
            ThemePreference::Auto,
        ][index];
        self.preferences.theme = self.theme_preference;
        for state in [&self.settings_appearance_theme, &self.settings_footer_theme] {
            state.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::new(index)), window, cx);
            });
        }
        self.settings_saved = true;
        self.persist_active_session();
        cx.notify();
    }
    pub fn edit_automation(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let job = id
            .as_ref()
            .and_then(|id| self.automations.iter().find(|job| &job.id == id))
            .cloned();
        self.automation_name.update(cx, |input, cx| {
            input.set_value(
                job.as_ref().map(|j| j.name.clone()).unwrap_or_default(),
                window,
                cx,
            )
        });
        self.automation_prompt.update(cx, |input, cx| {
            input.set_value(
                job.as_ref().map(|j| j.prompt.clone()).unwrap_or_default(),
                window,
                cx,
            )
        });
        self.automation_minutes.update(cx, |input, cx| {
            input.set_value(
                job.as_ref().map(|j| j.minutes).unwrap_or(60).to_string(),
                window,
                cx,
            )
        });
        self.automation_schedule_kind = job
            .as_ref()
            .map(|j| j.schedule_kind)
            .unwrap_or(desktop_state::AutomationScheduleKind::Interval);
        self.automation_use_worktree = job.as_ref().map(|j| j.use_worktree).unwrap_or(true);
        self.automation_reuse_thread = job.as_ref().map(|j| j.reuse_thread).unwrap_or(false);
        self.automation_trigger_kind = job
            .as_ref()
            .map(|j| j.trigger_kind)
            .unwrap_or(desktop_state::AutomationTriggerKind::Schedule);
        self.automation_trigger_filter_input.update(cx, |input, cx| {
            input.set_value(
                job.as_ref().map(|j| j.trigger_filter.clone()).unwrap_or_default(),
                window,
                cx,
            )
        });
        self.automation_cron_input.update(cx, |input, cx| {
            input.set_value(
                job.as_ref()
                    .map(|j| j.cron_expr.clone())
                    .unwrap_or_else(|| "0 9 * * *".into()),
                window,
                cx,
            )
        });
        self.automation_editing = id;
        self.automation_form = true;
        self.automation_error.clear();
        cx.notify();
    }
    pub fn save_automation(&mut self, cx: &mut Context<Self>) {
        let name = self.automation_name.read(cx).value().to_string();
        let prompt = self.automation_prompt.read(cx).value().to_string();
        let cron_expr = self.automation_cron_input.read(cx).value().trim().to_string();
        let minutes = match Automation::validate_schedule_localized(
            &name,
            &prompt,
            self.automation_schedule_kind,
            &self.automation_minutes.read(cx).value(),
            &cron_expr,
            self.language == Language::Chinese,
        ) {
            Ok(minutes) => minutes,
            Err(error) => {
                self.automation_error = error.into();
                cx.notify();
                return;
            }
        };
        let id = self
            .automation_editing
            .clone()
            .unwrap_or_else(desktop_state::new_id);
        let mut job = Automation {
            id: id.clone(),
            name,
            prompt,
            minutes,
            enabled: false,
            next_run: 0,
            schedule_kind: self.automation_schedule_kind,
            cron_expr: if cron_expr.is_empty() {
                "0 9 * * *".into()
            } else {
                cron_expr
            },
            use_worktree: self.automation_use_worktree,
            last_run_at: None,
            last_status: None,
            reuse_thread: self.automation_reuse_thread,
            reuse_thread_id: None,
            trigger_kind: self.automation_trigger_kind,
            trigger_filter: self
                .automation_trigger_filter_input
                .read(cx)
                .value()
                .trim()
                .to_string(),
            last_event_cursor: String::new(),
        };
        job.next_run = job.next_run_after(desktop_state::now());
        if let Some(index) = self.automations.iter().position(|j| j.id == id) {
            job.last_run_at = self.automations[index].last_run_at;
            job.last_status = self.automations[index].last_status.clone();
            job.reuse_thread_id = self.automations[index].reuse_thread_id.clone();
            job.last_event_cursor = self.automations[index].last_event_cursor.clone();
            self.automations[index] = job;
        } else {
            self.automations.push(job);
        }
        self.persist_active_session();
        if self.storage_read_failed || !self.storage_error.is_empty() {
            self.automation_error = self.storage_error.clone();
        } else {
            self.automation_form = false;
        }
        cx.notify();
    }
    pub fn add_approval_rule_from_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tool = self.rule_tool_input.read(cx).value().trim().to_string();
        let pattern = self.rule_pattern_input.read(cx).value().trim().to_string();
        if pattern.is_empty() {
            return;
        }
        let rule = pi_agent_core::ApprovalRule {
            id: desktop_state::new_id(),
            tool: if tool.is_empty() { "*".into() } else { tool },
            pattern,
            action: self.rule_action,
            scope: self.rule_scope,
            enabled: true,
            source: pi_agent_core::ApprovalRuleSource::Local,
        };
        match self.rule_scope {
            pi_agent_core::ApprovalRuleScope::Global => self.approval_rules.push(rule),
            pi_agent_core::ApprovalRuleScope::Project => self.project_approval_rules.push(rule),
        }
        self.rule_pattern_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.persist_active_session();
        cx.notify();
    }

    pub fn toggle_approval_rule(
        &mut self,
        scope: pi_agent_core::ApprovalRuleScope,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let list = match scope {
            pi_agent_core::ApprovalRuleScope::Global => &mut self.approval_rules,
            pi_agent_core::ApprovalRuleScope::Project => &mut self.project_approval_rules,
        };
        if let Some(rule) = list.iter_mut().find(|r| r.id == id) {
            rule.enabled = !rule.enabled;
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn remove_approval_rule(
        &mut self,
        scope: pi_agent_core::ApprovalRuleScope,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let list = match scope {
            pi_agent_core::ApprovalRuleScope::Global => &mut self.approval_rules,
            pi_agent_core::ApprovalRuleScope::Project => &mut self.project_approval_rules,
        };
        list.retain(|r| r.id != id);
        self.persist_active_session();
        cx.notify();
    }

    pub fn add_lifecycle_hook_from_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = self.hook_command_input.read(cx).value().trim().to_string();
        if command.is_empty() {
            return;
        }
        let name = self.hook_name_input.read(cx).value().trim().to_string();
        let matcher = self.hook_matcher_input.read(cx).value().trim().to_string();
        self.lifecycle_hooks.push(pi_agent_core::HookConfig {
            id: desktop_state::new_id(),
            name: if name.is_empty() {
                format!("{} Hook", self.hook_event.label_en())
            } else {
                name
            },
            event: self.hook_event,
            tool_matcher: (!matcher.is_empty()).then_some(matcher),
            command,
            timeout_secs: 30,
            block_on_failure: self.hook_block_on_failure,
            enabled: true,
            ..Default::default()
        });
        self.hook_name_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.hook_command_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.hook_matcher_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.persist_active_session();
        cx.notify();
    }

    pub fn toggle_lifecycle_hook(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(h) = self.lifecycle_hooks.iter_mut().find(|h| h.id == id) {
            h.enabled = !h.enabled;
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn remove_lifecycle_hook(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lifecycle_hooks.retain(|h| h.id != id);
        self.persist_active_session();
        cx.notify();
    }

    pub fn save_hooks_to_workspace_file(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        match pi_agent_core::hooks::save_workspace_hooks(&ws, &self.lifecycle_hooks) {
            Ok(path) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("Hooks 已保存：{}", path.display())
                } else {
                    format!("Hooks saved: {}", path.display())
                };
            }
            Err(err) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("保存 Hooks 失败：{err}")
                } else {
                    format!("Save hooks failed: {err}")
                };
            }
        }
        cx.notify();
    }

    pub fn rebuild_skill_registry(&mut self) {
        let active_plugin_skills = self
            .codex_plugins
            .as_ref()
            .map(|s| s.active_skills(&self.preferences.codex_plugin_overrides))
            .unwrap_or_default();
        self.skill_registry = SkillRegistry::with_workspace_and_plugin_skills(
            &self.active_workspace_dir(),
            active_plugin_skills,
        );
        self.skill_i18n_cache
            .apply_to_registry(&mut self.skill_registry);
    }

    pub(crate) fn active_plugin_agent_dirs(&self) -> Vec<PathBuf> {
        self.codex_plugins
            .as_ref()
            .map(|s| s.active_agent_dirs(&self.preferences.codex_plugin_overrides))
            .unwrap_or_default()
    }

    pub fn import_codex_mcp_servers(&mut self, cx: &mut Context<Self>) {
        let codex_home = pi_agent_core::codex_config::default_codex_dir();
        let ws = self.active_workspace_dir();
        let mut discovered =
            pi_agent_core::mcp::discover_all_mcp_servers(&ws, codex_home.as_deref());
        if let Some(ref snap) = self.codex_plugins {
            for srv in snap.active_mcp_servers(&self.preferences.codex_plugin_overrides) {
                if !discovered
                    .servers
                    .iter()
                    .any(|e| e.id == srv.id || e.name == srv.name)
                {
                    discovered.servers.push(srv);
                }
            }
        }
        if discovered.servers.is_empty() && discovered.skipped_private.is_empty() {
            self.mcp_notice = self
                .tr(
                    "~/.codex/config.toml 或工作区 .mcp.json 中未发现 MCP 配置",
                    "No MCP entries found in ~/.codex/config.toml or workspace .mcp.json",
                )
                .into();
            cx.notify();
            return;
        }
        let mut added = 0usize;
        for srv in discovered.servers {
            if !self
                .preferences
                .mcp_servers
                .iter()
                .any(|existing| existing.id == srv.id || existing.name == srv.name)
            {
                self.preferences.mcp_servers.push(srv);
                added += 1;
            }
        }
        let skipped = discovered.skipped_private.len();
        self.mcp_notice = if self.language == Language::Chinese {
            if skipped > 0 {
                format!("已同步导入 {added} 个 MCP 服务（已自动跳过 {skipped} 个 ChatGPT 私有宿主项）")
            } else {
                format!("已同步导入 {added} 个 MCP 服务")
            }
        } else if skipped > 0 {
            format!("Imported {added} MCP server(s) ({skipped} private host item(s) skipped)")
        } else {
            format!("Imported {added} MCP server(s) from Codex & workspace config")
        };
        self.persist_active_session();
        cx.notify();
    }

    pub fn add_custom_mcp_server_from_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.mcp_name_input.read(cx).value().trim().to_string();
        let target = self
            .mcp_command_or_url_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() || target.is_empty() {
            self.mcp_notice = self
                .tr("请填写名称和命令/URL", "Provide server name and command or URL")
                .into();
            cx.notify();
            return;
        }
        let args_raw = self.mcp_args_input.read(cx).value().trim().to_string();
        let args: Vec<String> = args_raw
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let hdr_raw = self.mcp_header_input.read(cx).value().trim().to_string();
        let mut headers = std::collections::HashMap::new();
        for pair in hdr_raw.split(',') {
            if let Some((k, v)) = pair.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                if !k.is_empty() {
                    headers.insert(k.to_string(), v.to_string());
                }
            }
        }
        let id = format!(
            "custom-{}",
            name.to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
        );
        let cfg = match self.mcp_transport {
            pi_agent_core::mcp::McpTransport::Stdio => pi_agent_core::mcp::McpServerConfig {
                id,
                name,
                command: target,
                args,
                enabled: false,
                transport: pi_agent_core::mcp::McpTransport::Stdio,
                ..Default::default()
            },
            pi_agent_core::mcp::McpTransport::StreamableHttp => {
                pi_agent_core::mcp::McpServerConfig {
                    id,
                    name,
                    url: target,
                    headers,
                    enabled: false,
                    transport: pi_agent_core::mcp::McpTransport::StreamableHttp,
                    ..Default::default()
                }
            }
            pi_agent_core::mcp::McpTransport::Sse => pi_agent_core::mcp::McpServerConfig {
                id,
                name,
                url: target,
                headers,
                enabled: false,
                transport: pi_agent_core::mcp::McpTransport::Sse,
                ..Default::default()
            },
        };
        self.mount_mcp_preset(cfg, cx);
        self.mcp_form_open = false;
        self.mcp_name_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.mcp_command_or_url_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.mcp_args_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.mcp_header_input
            .update(cx, |i, cx| i.clean(window, cx));
        cx.notify();
    }

    pub fn toggle_mcp_disabled_tool(
        &mut self,
        server_id: &str,
        tool_name: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(srv) = self
            .preferences
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == server_id)
        {
            if let Some(pos) = srv.disabled_tools.iter().position(|t| t == tool_name) {
                srv.disabled_tools.remove(pos);
            } else {
                srv.disabled_tools.push(tool_name.to_string());
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn open_new_skill_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.skill_editor_open = true;
        self.skill_editing_path = None;
        self.skill_slug_input.update(cx, |i, cx| i.clean(window, cx));
        self.skill_name_input.update(cx, |i, cx| i.clean(window, cx));
        self.skill_name_en_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.skill_desc_input.update(cx, |i, cx| i.clean(window, cx));
        self.skill_desc_en_input
            .update(cx, |i, cx| i.clean(window, cx));
        let default_body = self.t().skills_editor_body_default;
        self.skill_body_input
            .update(cx, |i, cx| i.set_value(default_body, window, cx));
        cx.notify();
    }

    pub fn open_edit_disk_skill(
        &mut self,
        entry: pi_agent_core::skills::DiskSkillEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.skill_editor_open = true;
        self.skill_editing_path = Some(entry.file_path);
        let slug = entry
            .id
            .strip_prefix("workspace-")
            .unwrap_or(&entry.id)
            .to_string();
        let body = if let Some(rest) = entry.raw_markdown.replace("\r\n", "\n").strip_prefix("---\n") {
            if let Some(end) = rest.find("\n---") {
                rest[end + 4..].trim().to_string()
            } else {
                entry.raw_markdown.clone()
            }
        } else {
            entry.raw_markdown.clone()
        };
        let name_en = if entry.name_en != entry.name {
            entry.name_en
        } else {
            String::new()
        };
        let desc_en = if entry.description_en != entry.description {
            entry.description_en
        } else {
            String::new()
        };
        self.skill_slug_input
            .update(cx, |i, cx| i.set_value(slug, window, cx));
        self.skill_name_input
            .update(cx, |i, cx| i.set_value(entry.name, window, cx));
        self.skill_name_en_input
            .update(cx, |i, cx| i.set_value(name_en, window, cx));
        self.skill_desc_input
            .update(cx, |i, cx| i.set_value(entry.description, window, cx));
        self.skill_desc_en_input
            .update(cx, |i, cx| i.set_value(desc_en, window, cx));
        self.skill_body_input
            .update(cx, |i, cx| i.set_value(body, window, cx));
        cx.notify();
    }

    pub fn save_skill_from_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.skill_name_input.read(cx).value().trim().to_string();
        let name_en = self
            .skill_name_en_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let slug = self.skill_slug_input.read(cx).value().trim().to_string();
        let desc = self.skill_desc_input.read(cx).value().trim().to_string();
        let desc_en = self
            .skill_desc_en_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let body = self.skill_body_input.read(cx).value().trim().to_string();
        if name.is_empty() || body.is_empty() {
            self.skill_status_notice = self.t().skills_notice_required.into();
            cx.notify();
            return;
        }
        let target_dir = if let Some(existing) = &self.skill_editing_path {
            if let Some(parent) = existing.parent() {
                let content = pi_agent_core::skills::format_skill_markdown(
                    &name, &name_en, &desc, &desc_en, &body,
                );
                if let Err(err) = std::fs::write(existing, content) {
                    self.skill_status_notice = err.to_string();
                    cx.notify();
                    return;
                }
                let _ = parent;
                existing.clone()
            } else {
                return;
            }
        } else {
            let root = self.active_workspace_dir().join(".codex-native/skills");
            match pi_agent_core::skills::save_bilingual_skill_markdown(
                &root, &slug, &name, &name_en, &desc, &desc_en, &body,
            ) {
                Ok(p) => p,
                Err(err) => {
                    self.skill_status_notice = err.to_string();
                    cx.notify();
                    return;
                }
            }
        };
        self.rebuild_skill_registry();
        self.skill_editor_open = false;
        self.skill_editing_path = None;
        self.skill_status_notice = format!("{}{}", self.t().skills_notice_saved_prefix, target_dir.display());
        let _ = window;
        cx.notify();
    }

    pub fn delete_disk_skill_entry(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = pi_agent_core::skills::delete_custom_skill(&path) {
            self.skill_status_notice = err.to_string();
        } else {
            self.rebuild_skill_registry();
            self.skill_status_notice = self.t().skills_notice_deleted.into();
        }
        cx.notify();
    }

    pub fn toggle_skill_enabled(&mut self, skill_id: &str, cx: &mut Context<Self>) {
        if !self.disabled_skills.remove(skill_id) {
            self.disabled_skills.insert(skill_id.to_string());
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn translate_skills(&mut self, only_skill_id: Option<String>, cx: &mut Context<Self>) {
        let targets = if let Some(ref id) = only_skill_id {
            self.skill_registry
                .get(id)
                .and_then(crate::skill_i18n::collect_single_target)
                .into_iter()
                .collect()
        } else {
            crate::skill_i18n::collect_untranslated_targets(
                self.skill_registry.all(),
                &self.skill_i18n_cache,
            )
        };
        if targets.is_empty() {
            self.skill_status_notice = self.t().skills_notice_nothing_to_translate.into();
            cx.notify();
            return;
        }
        self.run_translation_targets(targets, true, "外部技能", "external skill(s)", cx);
    }

    pub fn translate_codex_plugins(&mut self, cx: &mut Context<Self>) {
        let Some(ref snap) = self.codex_plugins else {
            return;
        };
        let targets = self.skill_i18n_cache.collect_plugin_targets(&snap.plugins);
        if targets.is_empty() {
            self.codex_plugin_notice = self
                .tr("所有插件均已有双语说明", "All plugins already have localized descriptions")
                .into();
            cx.notify();
            return;
        }
        self.run_translation_targets(targets, false, "插件说明", "plugin description(s)", cx);
    }

    pub fn translate_mcp_registry_results(&mut self, cx: &mut Context<Self>) {
        let targets = self
            .skill_i18n_cache
            .collect_mcp_targets(&self.mcp_registry_results);
        if targets.is_empty() {
            self.mcp_registry_notice = self
                .tr("搜索结果均已翻译", "All MCP results already localized")
                .into();
            cx.notify();
            return;
        }
        self.run_translation_targets(targets, false, "MCP 说明", "MCP description(s)", cx);
    }

    fn run_translation_targets(
        &mut self,
        targets: Vec<crate::skill_i18n::SkillTranslationInput>,
        rebuild_skills: bool,
        unit_zh: &'static str,
        unit_en: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.skill_translate_busy || targets.is_empty() {
            return;
        }
        let summary_model = self.preferences.model_routing.summary_model.trim();
        let override_model = (!summary_model.is_empty()).then_some(summary_model);
        let (model, extra_headers) = self.resolve_oneshot_model_config(override_model, 0.1);
        self.skill_translate_busy = true;
        self.skill_status_notice = self.t().skills_translating_btn.into();

        let worker = self.runtime.spawn(async move {
            let client = pi_agent_core::LlmClient::new().with_extra_headers(extra_headers);
            let mut results: Vec<(String, crate::skill_i18n::SkillTranslationEntry)> = Vec::new();
            let mut last_err: Option<String> = None;
            let now_ts = crate::desktop_state::now();

            for batch in targets.chunks(12) {
                let messages = crate::skill_i18n::build_translation_messages(batch);
                let (tx, mut rx) = tokio::sync::mpsc::channel(64);
                let drain = tokio::spawn(async move {
                    while rx.recv().await.is_some() {}
                });
                let reply = match client.stream_chat(&model, &messages, None, tx).await {
                    Ok(reply) => {
                        let _ = drain.await;
                        reply
                    }
                    Err(err) => {
                        let _ = drain.await;
                        last_err = Some(err.to_string());
                        continue;
                    }
                };
                match crate::skill_i18n::parse_translation_response(&reply.content) {
                    Ok(items) => {
                        for item in items {
                            if let Some(input) = batch.iter().find(|t| t.id == item.id) {
                                results.push((
                                    item.id,
                                    crate::skill_i18n::SkillTranslationEntry {
                                        fingerprint: input.fingerprint,
                                        name_zh: item.name_zh,
                                        name_en: item.name_en,
                                        description_zh: item.description_zh,
                                        description_en: item.description_en,
                                        updated_at: now_ts,
                                    },
                                ));
                            }
                        }
                    }
                    Err(err) => {
                        last_err = Some(err.to_string());
                    }
                }
            }

            if results.is_empty() {
                Err(last_err.unwrap_or_else(|| "No items were translated".into()))
            } else {
                Ok((results, last_err))
            }
        });

        self.skill_translate_task = Some(cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.skill_translate_busy = false;
                this.skill_translate_task = None;
                match res {
                    Ok(Ok((translated, partial_err))) => {
                        let count = translated.len();
                        for (id, entry) in translated {
                            this.skill_i18n_cache.entries.insert(id, entry);
                        }
                        let _ = this.skill_i18n_cache.save();
                        if rebuild_skills {
                            this.rebuild_skill_registry();
                        }
                        let base = if this.language == Language::Chinese {
                            format!("已翻译并缓存 {count} 项{unit_zh}")
                        } else {
                            format!("Translated and cached {count} {unit_en}")
                        };
                        let msg = if let Some(err) = partial_err {
                            if this.language == Language::Chinese {
                                format!("{base}（部分批次失败：{err}）")
                            } else {
                                format!("{base} (some batches failed: {err})")
                            }
                        } else {
                            base
                        };
                        if rebuild_skills {
                            this.skill_status_notice = msg;
                        } else {
                            this.codex_plugin_notice = msg.clone();
                            this.mcp_registry_notice = msg;
                        }
                    }
                    Ok(Err(err)) => {
                        let msg = if this.language == Language::Chinese {
                            format!("翻译失败：{err}")
                        } else {
                            format!("Translation failed: {err}")
                        };
                        this.skill_status_notice = msg.clone();
                        this.codex_plugin_notice = msg.clone();
                        this.mcp_registry_notice = msg;
                    }
                    Err(err) => {
                        let msg = if this.language == Language::Chinese {
                            format!("翻译失败：{err}")
                        } else {
                            format!("Translation failed: {err}")
                        };
                        this.skill_status_notice = msg.clone();
                        this.codex_plugin_notice = msg.clone();
                        this.mcp_registry_notice = msg;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn refresh_remote_marketplace(&mut self, cx: &mut Context<Self>) {
        if self.marketplace_loading {
            return;
        }
        let repo = self
            .marketplace_repo_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.preferences.marketplace_repo = repo.clone();
        self.persist_active_session();
        let effective_repo = if repo.is_empty() {
            pi_agent_core::DEFAULT_MARKETPLACE_REPO.to_string()
        } else {
            repo
        };
        let proxy = self.preferences.proxy.clone();
        let cache_path = crate::desktop_state::state_root().join("marketplace_cache.json");
        self.marketplace_loading = true;
        self.marketplace_notice = self.t().market_refreshing_btn.into();

        let worker = self.runtime.spawn(async move {
            let index = pi_agent_core::marketplace::fetch_marketplace_index(&effective_repo, &proxy)
                .await?;
            let _ = pi_agent_core::marketplace::save_cached_index(&cache_path, &index);
            Ok::<_, anyhow::Error>(index)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.marketplace_loading = false;
                match res {
                    Ok(Ok(index)) => {
                        let count = index.items.len();
                        this.marketplace_index = Some(index);
                        this.marketplace_notice = if this.language == Language::Chinese {
                            format!("已同步远程市场索引，共 {count} 个可用扩展")
                        } else {
                            format!("Synced remote marketplace ({count} items)")
                        };
                    }
                    Ok(Err(err)) => {
                        this.marketplace_notice = if this.language == Language::Chinese {
                            format!("拉取远程市场失败：{err}")
                        } else {
                            format!("Failed to sync marketplace: {err}")
                        };
                    }
                    Err(err) => {
                        this.marketplace_notice = err.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn install_marketplace_item(
        &mut self,
        item: pi_agent_core::marketplace::MarketplaceItem,
        cx: &mut Context<Self>,
    ) {
        if self.marketplace_installing_id.is_some() {
            return;
        }
        let is_zh = self.language == Language::Chinese;
        let display_name = item.localized_name(is_zh).to_string();
        let repo_raw = self
            .marketplace_repo_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let repo = if repo_raw.is_empty() {
            pi_agent_core::DEFAULT_MARKETPLACE_REPO.to_string()
        } else {
            repo_raw
        };
        let proxy = self.preferences.proxy.clone();

        match item.kind {
            pi_agent_core::marketplace::MarketplaceItemKind::Mcp => {
                match pi_agent_core::marketplace::build_marketplace_mcp_config(&item) {
                    Ok(cfg) => {
                        if let Some(existing) = self
                            .preferences
                            .mcp_servers
                            .iter_mut()
                            .find(|s| s.id == cfg.id || s.name == cfg.name)
                        {
                            *existing = cfg;
                        } else {
                            self.preferences.mcp_servers.push(cfg);
                        }
                        self.persist_active_session();
                        self.marketplace_notice = if is_zh {
                            format!("已添加 MCP：{display_name}（可在「设置 → 自动化与扩展」启用或配置环境变量）")
                        } else {
                            format!("Added MCP: {display_name} (enable and configure env vars in Settings)")
                        };
                    }
                    Err(err) => {
                        self.marketplace_notice = err.to_string();
                    }
                }
                cx.notify();
            }
            pi_agent_core::marketplace::MarketplaceItemKind::Skill => {
                self.marketplace_installing_id = Some(item.id.clone());
                self.marketplace_notice = if is_zh {
                    format!("正在安装技能：{display_name}...")
                } else {
                    format!("Installing skill: {display_name}...")
                };
                let skills_root = pi_agent_core::workspace_context::user_home_dir()
                    .unwrap_or_else(|| self.active_workspace_dir())
                    .join(".codex-native/skills");
                let worker = self.runtime.spawn(async move {
                    pi_agent_core::marketplace::install_marketplace_skill(
                        &repo,
                        &item,
                        &skills_root,
                        &proxy,
                    )
                    .await
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        this.marketplace_installing_id = None;
                        match res {
                            Ok(Ok(path)) => {
                                this.rebuild_skill_registry();
                                this.marketplace_notice = if this.language == Language::Chinese {
                                    format!("已安装技能「{display_name}」到 {}", path.display())
                                } else {
                                    format!("Installed skill '{display_name}' to {}", path.display())
                                };
                            }
                            Ok(Err(err)) => this.marketplace_notice = err.to_string(),
                            Err(err) => this.marketplace_notice = err.to_string(),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
            pi_agent_core::marketplace::MarketplaceItemKind::Agent => {
                self.marketplace_installing_id = Some(item.id.clone());
                self.marketplace_notice = if is_zh {
                    format!("正在安装子代理：{display_name}...")
                } else {
                    format!("Installing subagent: {display_name}...")
                };
                let agents_dir = pi_agent_core::workspace_context::user_home_dir()
                    .map(|h| h.join(".codex-native/agents"))
                    .unwrap_or_else(|| self.active_workspace_dir().join(".agents/agents"));
                let worker = self.runtime.spawn(async move {
                    pi_agent_core::marketplace::install_marketplace_agent(
                        &repo,
                        &item,
                        &agents_dir,
                        &proxy,
                    )
                    .await
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        this.marketplace_installing_id = None;
                        match res {
                            Ok(Ok(path)) => {
                                this.marketplace_notice = if this.language == Language::Chinese {
                                    format!("已安装子代理「{display_name}」到 {}", path.display())
                                } else {
                                    format!(
                                        "Installed subagent '{display_name}' to {}",
                                        path.display()
                                    )
                                };
                            }
                            Ok(Err(err)) => this.marketplace_notice = err.to_string(),
                            Err(err) => this.marketplace_notice = err.to_string(),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
            pi_agent_core::marketplace::MarketplaceItemKind::Prompt => {
                self.marketplace_installing_id = Some(item.id.clone());
                self.marketplace_notice = if is_zh {
                    format!("正在安装命令模板：{display_name}...")
                } else {
                    format!("Installing prompt template: {display_name}...")
                };
                let home = pi_agent_core::workspace_context::user_home_dir();
                let prompts_dir = pi_agent_core::custom_prompts::default_user_prompts_dir(
                    home.as_deref(),
                )
                .unwrap_or_else(|| {
                    pi_agent_core::custom_prompts::project_prompts_dir(&self.active_workspace_dir())
                });
                let worker = self.runtime.spawn(async move {
                    pi_agent_core::marketplace::install_marketplace_prompt(
                        &repo,
                        &item,
                        &prompts_dir,
                        &proxy,
                    )
                    .await
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        this.marketplace_installing_id = None;
                        match res {
                            Ok(Ok(path)) => {
                                this.refresh_custom_prompts();
                                this.marketplace_notice = if this.language == Language::Chinese {
                                    format!("已安装斜杠命令模板「{display_name}」到 {}", path.display())
                                } else {
                                    format!(
                                        "Installed prompt template '{display_name}' to {}",
                                        path.display()
                                    )
                                };
                            }
                            Ok(Err(err)) => this.marketplace_notice = err.to_string(),
                            Err(err) => this.marketplace_notice = err.to_string(),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
            pi_agent_core::marketplace::MarketplaceItemKind::Plugin => {
                let Some(managed_root) = pi_agent_core::default_managed_plugins_dir() else {
                    self.marketplace_notice = self
                        .tr("无法定位托管插件目录", "Cannot resolve managed plugins directory")
                        .into();
                    cx.notify();
                    return;
                };
                self.marketplace_installing_id = Some(item.id.clone());
                self.marketplace_notice = if is_zh {
                    format!("正在同步插件：{display_name}...")
                } else {
                    format!("Syncing plugin: {display_name}...")
                };
                let plugin_repo = item
                    .repository
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        pi_agent_core::marketplace::parse_marketplace_repo(&repo)
                            .ok()
                            .and_then(|s| s.git_clone_url())
                            .unwrap_or_else(|| repo.clone())
                    });
                let ext_codex_home = pi_agent_core::codex_config::default_codex_dir();
                let auto_sync = self.preferences.codex_auto_sync_enabled;
                let worker = self.runtime.spawn_blocking(move || {
                    let outcome = pi_agent_core::install_marketplace_from_url_to_managed(
                        &managed_root,
                        None,
                        &plugin_repo,
                        None,
                        &proxy,
                    )?;
                    let snap = pi_agent_core::discover_managed_and_external_codex_plugins(
                        Some(&managed_root),
                        ext_codex_home.as_deref(),
                        auto_sync,
                    );
                    Ok::<_, anyhow::Error>((outcome, snap))
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        this.marketplace_installing_id = None;
                        match res {
                            Ok(Ok((outcome, snap))) => {
                                this.codex_plugins = Some(snap);
                                this.rebuild_skill_registry();
                                this.marketplace_notice = if this.language == Language::Chinese {
                                    format!(
                                        "已同步插件「{display_name}」（{} 个插件可用）",
                                        outcome.installed_plugins.len()
                                    )
                                } else {
                                    format!(
                                        "Synced plugin '{display_name}' ({} plugin(s) ready)",
                                        outcome.installed_plugins.len()
                                    )
                                };
                            }
                            Ok(Err(err)) => this.marketplace_notice = err.to_string(),
                            Err(err) => this.marketplace_notice = err.to_string(),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
        }
    }

    pub fn install_skill_from_github_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = self.skill_github_input.read(cx).value().trim().to_string();
        if repo.is_empty() {
            return;
        }
        let dest = pi_agent_core::workspace_context::user_home_dir()
            .unwrap_or_else(|| self.active_workspace_dir())
            .join(".codex-native/skills");
        let proxy = self.preferences.proxy.clone();
        self.skill_status_notice = self.t().skills_notice_installing_gh.into();
        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::skills::install_skills_from_github_with_proxy(&repo, &dest, &proxy)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Ok(paths)) => {
                            this.skill_github_input
                                .update(cx, |i, cx| i.clean(window, cx));
                            this.rebuild_skill_registry();
                            this.skill_status_notice = if this.language == Language::Chinese {
                                format!("成功安装 {} 个技能", paths.len())
                            } else {
                                format!("Installed {} skill(s)", paths.len())
                            };
                        }
                        Ok(Err(err)) => this.skill_status_notice = err.to_string(),
                        Err(err) => this.skill_status_notice = err.to_string(),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn refresh_github_panel(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh_loading = true;
        self.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            let prs = github::list_open_prs(&ws, &proxy);
            let issues = github::list_open_issues(&ws, &proxy);
            let runs = github::list_workflow_runs(&ws, &proxy).unwrap_or_default();
            (prs, issues, runs)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh_loading = false;
                match res {
                    Ok((Ok(prs), Ok(issues), runs)) => {
                        this.gh_prs = prs;
                        this.gh_issues = issues;
                        this.gh_workflow_runs = runs;
                    }
                    Ok((Err(err), _, runs)) | Ok((_, Err(err), runs)) => {
                        this.gh_error = err.to_string();
                        if !runs.is_empty() {
                            this.gh_workflow_runs = runs;
                        }
                    }
                    Err(err) => this.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn checkout_pr_to_worktree(
        &mut self,
        pr: github::GhPrSummary,
        review_immediately: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace_dir.clone();
        self.gh_loading = true;
        self.gh_error.clear();
        let pr_num = pr.number;
        let worker = self
            .runtime
            .spawn_blocking(move || pi_agent_core::worktree::create_worktree_for_pr(&ws, pr_num));
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh_loading = false;
                    match res {
                        Ok(Ok(wt)) => {
                            let new_id = desktop_state::new_id();
                            let mut s = Session::new(
                                new_id.clone(),
                                format!("PR #{}: {}", pr.number, pr.title),
                            );
                            s.set_engine(this.preferences.engine);
                            s.worktree_path = Some(wt.path.display().to_string());
                            s.worktree_branch = Some(wt.branch);
                            this.session_summaries.insert(
                                new_id.clone(),
                                desktop_state::SessionSummary::from_session(&s),
                            );
                            this.session_history.insert(new_id.clone(), s);
                            this.conversations.insert(
                                0,
                                ConversationItem {
                                    id: new_id.clone(),
                                    title: format!("PR #{}", pr.number),
                                    is_active: false,
                                },
                            );
                            this.switch_to_session(&new_id, window, cx);
                            if review_immediately {
                                let prompt = format!(
                                    "Please review GitHub PR #{} ({})\nBranch: {} -> {}\nURL: {}\nInspect the diff vs `{}` and list any bugs, edge cases, or missing tests.",
                                    pr.number, pr.title, pr.head_ref, pr.base_ref, pr.url, pr.base_ref
                                );
                                this.submit_prompt(prompt, cx);
                            }
                            this.refresh_worktrees_panel(cx);
                        }
                        Ok(Err(err)) => this.gh_error = err.to_string(),
                        Err(err) => this.gh_error = err.to_string(),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn start_thread_from_issue(
        &mut self,
        issue: github::GhIssueSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_conversation(window, cx);
        let prompt = format!(
            "Implement / resolve GitHub Issue #{}: {}\nAuthor: {}\nURL: {}\n\nIssue Description:\n{}",
            issue.number, issue.title, issue.author, issue.url, issue.body
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn load_pr_comments_panel(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_pr_review_comments(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(comments)) => {
                        this.gh_selected_pr_comments.retain(|(n, _)| *n != pr_number);
                        this.gh_selected_pr_comments.push((pr_number, comments));
                    }
                    Ok(Err(err)) => this.gh_error = err.to_string(),
                    Err(err) => this.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn watch_github_pr(&mut self, pr: github::GhPrSummary, cx: &mut Context<Self>) {
        let now = desktop_state::now();
        let specs = [
            (
                format!("watch-pr-{}-ci", pr.number),
                format!("PR #{} CI Auto-Fix", pr.number),
                desktop_state::AutomationTriggerKind::GitHubCiFailed,
                format!(
                    "CI failed on PR #{} (`{}` -> `{}`). Inspect logs, fix the root cause in this PR worktree, run local verification tests, and summarize the changes.",
                    pr.number, pr.head_ref, pr.base_ref
                ),
            ),
            (
                format!("watch-pr-{}-comments", pr.number),
                format!("PR #{} Review Comments", pr.number),
                desktop_state::AutomationTriggerKind::GitHubPrComments,
                format!(
                    "New review comment posted on PR #{} (`{}`). Inspect the inline feedback, address the comment cleanly in this PR worktree, and verify with tests.",
                    pr.number, pr.head_ref
                ),
            ),
        ];
        for (id, name, trigger_kind, prompt) in specs {
            if let Some(existing) = self.automations.iter_mut().find(|j| j.id == id) {
                existing.enabled = true;
                existing.use_worktree = true;
                existing.trigger_filter = pr.head_ref.clone();
                existing.next_run = now;
            } else {
                self.automations.push(desktop_state::Automation {
                    id,
                    name,
                    prompt,
                    minutes: 5,
                    enabled: true,
                    next_run: now,
                    schedule_kind: desktop_state::AutomationScheduleKind::Interval,
                    cron_expr: "*/5 * * * *".into(),
                    use_worktree: true,
                    last_run_at: None,
                    last_status: None,
                    reuse_thread: false,
                    reuse_thread_id: None,
                    trigger_kind,
                    trigger_filter: pr.head_ref.clone(),
                    last_event_cursor: String::new(),
                });
            }
        }
        self.persist_active_session();
        self.worktree_notice = if self.language == Language::Chinese {
            format!("已开启 PR #{} CI 失败与评论自动修复守护", pr.number)
        } else {
            format!("Watching PR #{} for CI failures & review comments (5m loop)", pr.number)
        };
        cx.notify();
    }

    pub fn push_pr_automation_fix(&mut self, session_id: String, cx: &mut Context<Self>) {
        let Some(sess) = self.session_ref(&session_id).cloned() else {
            self.worktree_notice = "Session not found for push".into();
            cx.notify();
            return;
        };
        let Some(wt_raw) = sess.worktree_path.as_deref() else {
            self.worktree_notice = "This automation run has no isolated worktree to push".into();
            cx.notify();
            return;
        };
        let wt_path = PathBuf::from(wt_raw);
        let branch = sess.worktree_branch.clone();
        let proxy = self.preferences.proxy.clone();
        self.worktree_notice = if self.language == Language::Chinese {
            "正在推送修复分支到 origin...".into()
        } else {
            "Pushing fix branch to origin...".into()
        };
        let worker = self.runtime.spawn_blocking(move || {
            github::push_worktree_branch(&wt_path, branch.as_deref(), &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(msg)) => this.worktree_notice = msg,
                    Ok(Err(err)) => this.worktree_notice = format!("Push failed: {err:#}"),
                    Err(err) => this.worktree_notice = format!("Push task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn fix_pr_with_comments_and_ci(
        &mut self,
        pr: github::GhPrSummary,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh_loading = true;
        let pr_num = pr.number;
        let branch = pr.head_ref.clone();
        let worker = self.runtime.spawn_blocking(move || {
            let comments = github::fetch_pr_review_comments(&ws, pr_num, &proxy).unwrap_or_default();
            let ci_logs = github::fetch_failed_ci_logs(&ws, &branch, &proxy).unwrap_or_default();
            (comments, ci_logs)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh_loading = false;
                if let Ok((comments, ci_logs)) = res {
                    let mut prompt = format!(
                        "Fix PR #{} ({}) on branch `{}`.\nChecks: {}\nURL: {}\n",
                        pr.number, pr.title, pr.head_ref, pr.checks_summary, pr.url
                    );
                    if !comments.is_empty() {
                        prompt.push_str("\n### Inline Review Comments:\n");
                        for c in comments.iter().take(20) {
                            let loc = match c.line {
                                Some(ln) => format!("{}:L{ln}", c.path),
                                None => c.path.clone(),
                            };
                            prompt.push_str(&format!("- `{loc}` (@{}): {}\n", c.author, c.body));
                        }
                    }
                    if !ci_logs.trim().is_empty() {
                        prompt.push_str("\n### Failed CI Logs:\n```text\n");
                        prompt.push_str(ci_logs.trim());
                        prompt.push_str("\n```\n");
                    }
                    prompt.push_str("\nAddress all review feedback and CI failures, then run tests to verify.");
                    this.submit_prompt(prompt, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn publish_review_comments_to_pr(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.review.comments.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let body = crate::review::format_review_comments_prompt(&self.review.comments);
        self.gh_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::post_pr_review_comment(&ws, pr_number, &body, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh_loading = false;
                match res {
                    Ok(Ok(url)) => {
                        this.review.comments.clear();
                        this.review_action_notice = format!("Posted review to PR #{pr_number}: {url}");
                    }
                    Ok(Err(err)) => this.gh_error = err.to_string(),
                    Err(err) => this.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn refresh_worktrees_panel(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_dir.clone();
        let base_branch = if self.review.active_branch.trim().is_empty() {
            "main".to_string()
        } else {
            self.review.active_branch.clone()
        };
        self.detected_devcontainer = pi_agent_core::discover_devcontainer(&ws);
        self.worktree_loading = true;
        self.worktree_notice.clear();
        let worker = self.runtime.spawn_blocking(move || {
            let entries = pi_agent_core::worktree::list_worktree_entries(&ws)?;
            let health =
                pi_agent_core::worktree::inspect_worktree_health(&ws, &base_branch).unwrap_or_default();
            Ok::<_, anyhow::Error>((entries, health))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.worktree_loading = false;
                match res {
                    Ok(Ok((list, health))) => {
                        this.worktree_entries = list;
                        this.worktree_health = health;
                    }
                    Ok(Err(err)) => this.worktree_notice = err.to_string(),
                    Err(err) => this.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn sync_worktree_from_base_action(
        &mut self,
        wt_path: PathBuf,
        base_branch: String,
        rebase: bool,
        cx: &mut Context<Self>,
    ) {
        if self.worktree_loading {
            return;
        }
        self.worktree_loading = true;
        let base = if base_branch.trim().is_empty() {
            "main".to_string()
        } else {
            base_branch
        };
        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::worktree::sync_worktree_from_base(&wt_path, &base, rebase)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.worktree_loading = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.worktree_notice = msg;
                        this.refresh_worktrees_panel(cx);
                    }
                    Ok(Err(err)) => this.worktree_notice = err.to_string(),
                    Err(err) => this.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn prune_stale_worktrees_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_dir.clone();
        let base = if self.review.active_branch.trim().is_empty() {
            "main".to_string()
        } else {
            self.review.active_branch.clone()
        };
        self.worktree_loading = true;
        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::worktree::prune_stale_worktrees(&ws, &base, 7)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.worktree_loading = false;
                match res {
                    Ok(Ok(removed)) => {
                        this.worktree_notice = if this.language == Language::Chinese {
                            format!("已清理 {} 个已合并或超过 7 天未动的干净 Worktree", removed.len())
                        } else {
                            format!("Pruned {} merged or clean stale (7d+) worktree(s)", removed.len())
                        };
                        this.refresh_worktrees_panel(cx);
                    }
                    Ok(Err(err)) => this.worktree_notice = err.to_string(),
                    Err(err) => this.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn prune_merged_worktrees_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_dir.clone();
        self.worktree_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || pi_agent_core::worktree::prune_merged_worktrees(&ws));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.worktree_loading = false;
                match res {
                    Ok(Ok(removed)) => {
                        this.worktree_notice = if this.language == Language::Chinese {
                            format!("已清理 {} 个已合并或失效 Worktree", removed.len())
                        } else {
                            format!("Pruned {} merged/stale worktree(s)", removed.len())
                        };
                        this.refresh_worktrees_panel(cx);
                    }
                    Ok(Err(err)) => this.worktree_notice = err.to_string(),
                    Err(err) => this.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn remove_worktree_panel_entry(
        &mut self,
        path: PathBuf,
        branch: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace_dir.clone();
        self.worktree_loading = true;
        let worker = self.runtime.spawn_blocking(move || {
            let b = (!branch.trim().is_empty()).then_some(branch);
            pi_agent_core::worktree::remove_thread_worktree(&ws, &path, b.as_deref(), true)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.worktree_loading = false;
                match res {
                    Ok(Ok(())) => this.refresh_worktrees_panel(cx),
                    Ok(Err(err)) => this.worktree_notice = err.to_string(),
                    Err(err) => this.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_file_tree_dir(&mut self, rel_dir: String, cx: &mut Context<Self>) {
        if !self.file_tree_expanded.remove(&rel_dir) {
            self.file_tree_expanded.insert(rel_dir);
        }
        self.notify_review(cx);
    }

    pub fn open_file_preview(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        if rel_path.to_ascii_lowercase().ends_with(".pdf") {
            self.selected_preview_file = Some(rel_path.clone());
            self.preview_file_content.clear();
            self.file_preview_pdf = None;
            self.preview_line_start = None;
            self.preview_line_end = None;
            self.preview_edit_mode = false;
            self.preview_save_notice = self
                .tr("正在解析 PDF 文本预览…", "Extracting PDF preview…")
                .into();
            self.right_panel_tab = RightPanelTab::Files;
            self.review_visible = true;
            let worker = self.runtime.spawn_blocking(move || {
                let root = std::fs::canonicalize(&ws)?;
                let target = std::fs::canonicalize(root.join(&rel_path))?;
                anyhow::ensure!(target.starts_with(&root), "PDF path escapes workspace");
                pi_agent_core::extract_pdf_preview(&target, 48_000)
            });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    this.preview_save_notice.clear();
                    match res {
                        Ok(Ok(pdf)) => this.file_preview_pdf = Some(pdf),
                        Ok(Err(err)) => this.review_action_notice = err.to_string(),
                        Err(err) => this.review_action_notice = err.to_string(),
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        self.file_preview_pdf = None;
        match file_browser::read_preview_file(&ws, &rel_path, 128 * 1024) {
            Ok(text) => {
                self.selected_preview_file = Some(rel_path);
                self.preview_file_content = text;
                self.preview_line_start = None;
                self.preview_line_end = None;
                self.preview_edit_mode = false;
                self.preview_save_notice.clear();
                self.right_panel_tab = RightPanelTab::Files;
                self.review_visible = true;
            }
            Err(err) => {
                self.review_action_notice = err.to_string();
            }
        }
        cx.notify();
    }

    pub(crate) fn new_transcript_list(&self, cx: &Context<Self>) -> gpui::ListState {
        let list = gpui::ListState::new(0, gpui::ListAlignment::Bottom, px(300.));
        list.set_follow_mode(gpui::FollowMode::Tail);
        let weak = cx.weak_entity();
        list.set_scroll_handler(move |event, _window, cx| {
            let following = event.is_following_tail;
            let _ = weak.update(cx, |this, cx| {
                if this.scroll_pinned != following {
                    this.scroll_pinned = following;
                    this.notify_transcript(cx);
                }
            });
        });
        list
    }

    pub fn open_file_preview_at_line(
        &mut self,
        rel_path: String,
        line: usize,
        cx: &mut Context<Self>,
    ) {
        self.open_file_preview(rel_path, cx);
        if self.selected_preview_file.is_some() {
            self.preview_line_start = Some(line);
            self.preview_line_end = Some(line);
            self.file_preview_scroll
                .scroll_to_item(line.saturating_sub(1), gpui::ScrollStrategy::Center);
        }
        cx.notify();
    }

    pub fn select_preview_line(&mut self, line: usize, cx: &mut Context<Self>) {
        match (self.preview_line_start, self.preview_line_end) {
            (Some(s), Some(e)) if s == e && line != s => {
                self.preview_line_start = Some(s.min(line));
                self.preview_line_end = Some(s.max(line));
            }
            _ => {
                self.preview_line_start = Some(line);
                self.preview_line_end = Some(line);
            }
        }
        self.notify_review(cx);
    }

    pub fn send_preview_snippet_to_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rel_path) = self.selected_preview_file.clone() else {
            return;
        };
        let lo = self.preview_line_start.unwrap_or(1);
        let hi = self.preview_line_end.unwrap_or(lo);
        let snippet =
            file_browser::format_line_range_snippet(&rel_path, &self.preview_file_content, lo, hi);
        let cur = self.input_state.read(cx).value().to_string();
        let next = if cur.trim().is_empty() {
            format!("{snippet}\n")
        } else {
            format!("{}\n\n{snippet}\n", cur.trim_end())
        };
        self.input_state.update(cx, |i, cx| {
            i.set_value(next.clone(), window, cx);
            i.focus(window, cx);
        });
        self.drafts.insert(self.session.id.clone(), next);
        cx.notify();
    }

    pub fn preview_checkpoint_file(
        &mut self,
        turn_id: String,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.session_workspace_dir(&self.session.id);
        let preview = self
            .task_states
            .get(&self.session.id)
            .and_then(|st| st.rewind_records.get(&turn_id))
            .and_then(|rec| rec.files.iter().find(|f| f.path == rel_path))
            .map(|baseline| pi_agent_core::rewind::preview_file_checkpoint_diff(&ws, baseline))
            .unwrap_or_default();
        self.selected_checkpoint_turn = Some(turn_id);
        self.selected_checkpoint_file = Some(rel_path);
        self.checkpoint_diff_preview = preview;
        cx.notify();
    }

    pub fn rewind_checkpoint_single_file_action(
        &mut self,
        turn_id: String,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.session_workspace_dir(&self.session.id);
        let Some(rec) = self
            .task_states
            .get(&self.session.id)
            .and_then(|st| st.rewind_records.get(&turn_id))
            .cloned()
        else {
            return;
        };
        match pi_agent_core::rewind::rewind_single_file(&ws, &rec, &rel_path, true) {
            Ok(pi_agent_core::rewind::RewindOutcome::Restored { .. }) => {
                self.checkpoint_diff_preview = format!("Restored `{rel_path}` from turn {turn_id}");
                self.refresh_review(cx);
            }
            Ok(other) => {
                self.checkpoint_diff_preview = format!("Single-file rewind status: {other:?}");
            }
            Err(err) => {
                self.checkpoint_diff_preview = format!("Rewind error: {err}");
            }
        }
        cx.notify();
    }

    pub fn export_active_session_markdown(&mut self, cx: &mut Context<Self>) {
        let md = github::export_session_markdown(&self.session);
        let filename = format!("{}.md", self.session.id);
        let dest = self.active_workspace_dir().join(&filename);
        match std::fs::write(&dest, md) {
            Ok(()) => {
                self.export_notice = format!("Exported Markdown: {}", dest.display());
            }
            Err(err) => self.export_notice = err.to_string(),
        }
        cx.notify();
    }

    pub fn export_active_session_json(&mut self, cx: &mut Context<Self>) {
        let filename = format!("{}.session.json", self.session.id);
        let dest = self.active_workspace_dir().join(&filename);
        match github::export_session_json(&self.session)
            .and_then(|json| Ok(std::fs::write(&dest, json)?))
        {
            Ok(()) => {
                self.export_notice = format!("Exported JSON: {}", dest.display());
            }
            Err(err) => self.export_notice = err.to_string(),
        }
        cx.notify();
    }

    pub fn share_active_session_gist(&mut self, cx: &mut Context<Self>) {
        let md = github::export_session_markdown(&self.session);
        let filename = format!("codex-session-{}.md", self.session.id);
        let desc = format!("Codex Native session: {}", self.session.title);
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.export_notice = self
            .tr("正在上传至 GitHub Gist...", "Creating GitHub Gist...")
            .into();
        let worker = self.runtime.spawn_blocking(move || {
            github::create_github_gist(&ws, &filename, &md, false, &desc, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(url)) => this.export_notice = format!("Gist created: {url}"),
                    Ok(Err(err)) => this.export_notice = format!("Gist error: {err}"),
                    Err(err) => this.export_notice = format!("Gist error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn handle_dropped_external_paths(
        &mut self,
        paths: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_session_executing(&self.session.id) || paths.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let canon_ws = std::fs::canonicalize(&ws).ok();
        let mut attached_count = 0usize;
        for path in paths {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_lowercase)
                .unwrap_or_default();
            if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
                if let Ok(bytes) = std::fs::read(path) {
                    let fmt = if ext == "jpg" { "jpeg" } else { ext.as_str() };
                    if self.attach_image_bytes(&bytes, fmt, cx) {
                        attached_count += 1;
                    }
                }
                continue;
            }
            if let (Some(root), Ok(canon_file)) = (&canon_ws, std::fs::canonicalize(path)) {
                if let Ok(rel) = canon_file.strip_prefix(root) {
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    self.attach_draft_file(rel_str, cx);
                    attached_count += 1;
                    continue;
                }
            }
            let display_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("dropped-file");
            if let Ok(text) = std::fs::read_to_string(path) {
                let snippet: String = text.chars().take(6000).collect();
                let block = format!("\n\n### Dropped File: `{display_name}`\n```\n{snippet}\n```\n");
                let cur = self.input_state.read(cx).value().to_string();
                let next = format!("{cur}{block}");
                self.input_state.update(cx, |i, cx| i.set_value(next.clone(), window, cx));
                self.drafts.insert(self.session.id.clone(), next);
                attached_count += 1;
            }
        }
        if attached_count > 0 {
            self.status_message = if self.language == Language::Chinese {
                format!("已添加 {attached_count} 个拖拽附件")
            } else {
                format!("Attached {attached_count} dropped item(s)")
            };
        }
        cx.notify();
    }

    // ── Network & GitHub Proxy ──────────────────────────────────────────────

    pub fn save_proxy_settings(&mut self, cx: &mut Context<Self>) {
        self.preferences.proxy.http_proxy = self.proxy_http_input.read(cx).value().trim().to_string();
        self.preferences.proxy.https_proxy = self.proxy_https_input.read(cx).value().trim().to_string();
        self.preferences.proxy.all_proxy = self.proxy_all_input.read(cx).value().trim().to_string();
        self.preferences.proxy.gh_clone_proxy =
            self.proxy_gh_clone_input.read(cx).value().trim().to_string();
        self.preferences.proxy.github_api_proxy =
            self.proxy_gh_api_input.read(cx).value().trim().to_string();
        self.schedule_save(cx);
        self.proxy_notice = self
            .tr(
                "代理配置已保存（将作用于 GitHub CLI、克隆与同步）",
                "Proxy settings saved (applies to gh CLI, git clone & sync)",
            )
            .into();
        cx.notify();
    }

    pub fn clear_proxy_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.proxy = pi_agent_core::ProxyConfig::default();
        for input in [
            &self.proxy_http_input,
            &self.proxy_https_input,
            &self.proxy_all_input,
            &self.proxy_gh_clone_input,
            &self.proxy_gh_api_input,
        ] {
            input.update(cx, |i, cx| i.set_value("", window, cx));
        }
        self.schedule_save(cx);
        self.proxy_notice = self.tr("已清空代理设置", "Cleared proxy settings").into();
        cx.notify();
    }

    // ── Private GitHub Gist E2E Session Sync ────────────────────────────────

    pub fn save_gist_sync_settings(&mut self, cx: &mut Context<Self>) {
        self.preferences.gist_sync.gist_id =
            self.gist_id_input.read(cx).value().trim().to_string();
        let pass = self.gist_passphrase_input.read(cx).value().trim().to_string();
        let tok = self.gist_token_input.read(cx).value().trim().to_string();
        let store = CredentialStore::new(CredentialStore::default_path());
        if !pass.is_empty() {
            if let Err(err) = store.save_named_secret("gist_sync_passphrase", &pass) {
                self.gist_sync_status = format!("Failed to save passphrase: {err}");
                cx.notify();
                return;
            }
        }
        if !tok.is_empty() {
            if let Err(err) = store.save_named_secret("gist_sync_token", &tok) {
                self.gist_sync_status = format!("Failed to save GitHub token: {err}");
                cx.notify();
                return;
            }
        }
        self.schedule_save(cx);
        self.gist_sync_status = self
            .tr(
                "Gist 同步配置已保存（密钥与口令仅存入本地凭证库）",
                "Gist sync settings saved (secrets kept in CredentialStore only)",
            )
            .into();
        cx.notify();
    }

    pub fn toggle_gist_sync_enabled(&mut self, cx: &mut Context<Self>) {
        self.preferences.gist_sync.enabled = !self.preferences.gist_sync.enabled;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_gist_auto_sync(&mut self, cx: &mut Context<Self>) {
        self.preferences.gist_sync.auto_sync = !self.preferences.gist_sync.auto_sync;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn gist_sync_push_now(&mut self, cx: &mut Context<Self>) {
        if self.gist_sync_busy {
            return;
        }
        self.preferences.gist_sync.gist_id =
            self.gist_id_input.read(cx).value().trim().to_string();
        let typed_pass = self.gist_passphrase_input.read(cx).value().trim().to_string();
        let typed_tok = self.gist_token_input.read(cx).value().trim().to_string();
        let store = CredentialStore::new(CredentialStore::default_path());
        if !typed_pass.is_empty() {
            let _ = store.save_named_secret("gist_sync_passphrase", &typed_pass);
        }
        if !typed_tok.is_empty() {
            let _ = store.save_named_secret("gist_sync_token", &typed_tok);
        }
        let passphrase = if !typed_pass.is_empty() {
            typed_pass
        } else {
            store
                .get_named_secret("gist_sync_passphrase")
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        if passphrase.trim().is_empty() {
            self.gist_sync_status = self
                .tr(
                    "请先设置端到端加密口令 (Passphrase)",
                    "Enter an E2E encryption passphrase first",
                )
                .into();
            cx.notify();
            return;
        }
        let explicit_tok = if !typed_tok.is_empty() {
            Some(typed_tok)
        } else {
            store.get_named_secret("gist_sync_token").ok().flatten()
        };
        let proxy = self.preferences.proxy.clone();
        let cfg = self.preferences.gist_sync.clone();
        let project_key = self.workspace_dir.to_string_lossy().into_owned();

        let mut sessions: Vec<pi_agent_core::Session> =
            self.session_history.values().cloned().collect();
        if !self.session.messages.is_empty() {
            sessions.retain(|s| s.id != self.session.id);
            sessions.push(self.session.clone());
        }
        sessions.sort_by_key(|a| std::cmp::Reverse(a.updated_at));

        self.gist_sync_busy = true;
        self.gist_sync_status = self
            .tr("正在加密上传会话至私有 Gist...", "Encrypting & pushing sessions to private Gist...")
            .into();
        let worker = self.runtime.spawn(async move {
            let tok = pi_agent_core::gist_sync::resolve_github_token(
                explicit_tok.as_deref(),
                &proxy,
            )?;
            pi_agent_core::gist_sync::push_sessions_to_gist(
                &cfg,
                &tok,
                &passphrase,
                &project_key,
                &sessions,
                &proxy,
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gist_sync_busy = false;
                match res {
                    Ok(Ok(result)) => {
                        this.preferences.gist_sync.gist_id = result.gist_id.clone();
                        this.preferences.gist_sync.last_etag = result.etag.clone();
                        this.preferences.gist_sync.last_synced_at = Some(result.synced_at);
                        this.schedule_save(cx);
                        this.gist_sync_status = if this.language == Language::Chinese {
                            format!(
                                "已推送 {} 个加密会话到 Gist ({})",
                                result.pushed_sessions, result.gist_id
                            )
                        } else {
                            format!(
                                "Pushed {} encrypted session(s) to Gist ({})",
                                result.pushed_sessions, result.gist_id
                            )
                        };
                    }
                    Ok(Err(err)) => this.gist_sync_status = format!("Push failed: {err}"),
                    Err(err) => this.gist_sync_status = format!("Push task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn gist_sync_pull_now(&mut self, cx: &mut Context<Self>) {
        if self.gist_sync_busy {
            return;
        }
        self.preferences.gist_sync.gist_id =
            self.gist_id_input.read(cx).value().trim().to_string();
        if self.preferences.gist_sync.gist_id.trim().is_empty() {
            self.gist_sync_status = self
                .tr("请先填写 Gist ID 或先执行一次 Push 创建", "Enter a Gist ID or Push first to create one")
                .into();
            cx.notify();
            return;
        }
        let typed_pass = self.gist_passphrase_input.read(cx).value().trim().to_string();
        let typed_tok = self.gist_token_input.read(cx).value().trim().to_string();
        let store = CredentialStore::new(CredentialStore::default_path());
        if !typed_pass.is_empty() {
            let _ = store.save_named_secret("gist_sync_passphrase", &typed_pass);
        }
        if !typed_tok.is_empty() {
            let _ = store.save_named_secret("gist_sync_token", &typed_tok);
        }
        let passphrase = if !typed_pass.is_empty() {
            typed_pass
        } else {
            store
                .get_named_secret("gist_sync_passphrase")
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        if passphrase.trim().is_empty() {
            self.gist_sync_status = self
                .tr("缺少解密口令 (Passphrase)", "Missing decryption passphrase")
                .into();
            cx.notify();
            return;
        }
        let explicit_tok = if !typed_tok.is_empty() {
            Some(typed_tok)
        } else {
            store.get_named_secret("gist_sync_token").ok().flatten()
        };
        let proxy = self.preferences.proxy.clone();
        let cfg = self.preferences.gist_sync.clone();

        self.gist_sync_busy = true;
        self.gist_sync_status = self
            .tr("正在从私有 Gist 拉取会话...", "Pulling encrypted sessions from private Gist...")
            .into();
        let worker = self.runtime.spawn(async move {
            let tok = pi_agent_core::gist_sync::resolve_github_token(
                explicit_tok.as_deref(),
                &proxy,
            )?;
            pi_agent_core::gist_sync::pull_sessions_from_gist(&cfg, &tok, &passphrase, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gist_sync_busy = false;
                match res {
                    Ok(Ok(pi_agent_core::GistPullOutcome::NotModified { etag })) => {
                        this.preferences.gist_sync.last_etag = etag;
                        this.preferences.gist_sync.last_synced_at = Some(desktop_state::now());
                        this.schedule_save(cx);
                        this.gist_sync_status = this
                            .tr("远端 Gist 无变更 (304 Not Modified)", "Remote Gist up to date (304)")
                            .into();
                    }
                    Ok(Ok(pi_agent_core::GistPullOutcome::Updated {
                        sessions,
                        etag,
                        synced_at,
                        ..
                    })) => {
                        let mut local_map = this.session_history.clone();
                        local_map.insert(this.session.id.clone(), this.session.clone());
                        let (merged, count) =
                            pi_agent_core::gist_sync::merge_synced_sessions(&local_map, sessions);
                        for sess in merged {
                            if sess.id == this.session.id && !this.is_executing {
                                this.session = sess.clone();
                            }
                            if let Some(entry) =
                                this.conversations.iter_mut().find(|c| c.id == sess.id)
                            {
                                entry.title = sess.title.clone();
                            } else {
                                this.conversations.push(ConversationItem {
                                    id: sess.id.clone(),
                                    title: sess.title.clone(),
                                    is_active: sess.id == this.session.id,
                                });
                            }
                            this.session_summaries.insert(
                                sess.id.clone(),
                                desktop_state::SessionSummary::from_session(&sess),
                            );
                            this.session_history.insert(sess.id.clone(), sess);
                        }
                        this.preferences.gist_sync.last_etag = etag;
                        this.preferences.gist_sync.last_synced_at = Some(synced_at);
                        this.persist_active_session();
                        cx.emit(projects::ProjectEvent::RefreshTree);
                        this.gist_sync_status = if this.language == Language::Chinese {
                            format!("同步完成：合并更新 {count} 个会话")
                        } else {
                            format!("Pulled & merged {count} updated session(s)")
                        };
                    }
                    Ok(Err(err)) => this.gist_sync_status = format!("Pull failed: {err}"),
                    Err(err) => this.gist_sync_status = format!("Pull task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn start_gist_sync_poller(&mut self, cx: &mut Context<Self>) {
        self.gist_poll_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            let keep_going = this
                .update(cx, |this, cx| {
                    if !this.preferences.gist_sync.enabled
                        || !this.preferences.gist_sync.auto_sync
                        || this.preferences.gist_sync.gist_id.trim().is_empty()
                        || this.gist_sync_busy
                    {
                        return;
                    }
                    let interval = this.preferences.gist_sync.poll_interval_secs.max(60);
                    let last = this.preferences.gist_sync.last_synced_at.unwrap_or(0);
                    if desktop_state::now().saturating_sub(last) >= interval {
                        this.gist_sync_pull_now(cx);
                    }
                })
                .is_ok();
            if !keep_going {
                break;
            }
        }));
    }

    // ── Offline Automations -> GitHub Actions Workflow Export ───────────────

    pub fn export_automation_to_github_actions(
        &mut self,
        automation_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self.automations.iter().find(|j| j.id == automation_id).cloned() else {
            return;
        };
        let schedule = match job.schedule_kind {
            desktop_state::AutomationScheduleKind::Interval => {
                pi_agent_core::WorkflowSchedule::IntervalMinutes(job.minutes.max(5))
            }
            desktop_state::AutomationScheduleKind::Daily => {
                pi_agent_core::WorkflowSchedule::DailyUtc { hour: 2, minute: 0 }
            }
            desktop_state::AutomationScheduleKind::Weekly => {
                pi_agent_core::WorkflowSchedule::WeeklyUtc {
                    weekday: 1,
                    hour: 2,
                    minute: 0,
                }
            }
            desktop_state::AutomationScheduleKind::Cron => {
                pi_agent_core::WorkflowSchedule::Cron(job.cron_expr.clone())
            }
        };
        let slug = if job.name.trim().is_empty() {
            job.id.clone()
        } else {
            job.name.clone()
        };
        let spec = pi_agent_core::WorkflowExportSpec {
            name: job.name.clone(),
            slug,
            prompt: job.prompt.clone(),
            schedule,
            base_branch: "main".into(),
            model: self.model_identifier.clone(),
            create_pr: job.use_worktree,
        };
        let ws = self.active_workspace_dir();
        match pi_agent_core::github_actions::write_workflow_file(&ws, &spec) {
            Ok(path) => {
                let rel = path
                    .strip_prefix(&ws)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| path.display().to_string());
                self.automation_gh_notice = if self.language == Language::Chinese {
                    format!(
                        "已导出离线 GitHub Actions 工作流：{rel}（提交并推送到 GitHub 后将在关机时按计划运行；请确保仓库 Secret 已设置 CODEX_API_KEY）"
                    )
                } else {
                    format!(
                        "Exported offline GitHub Actions workflow: {rel} (push to GitHub to run while offline; ensure CODEX_API_KEY secret is set)"
                    )
                };
            }
            Err(err) => {
                self.automation_gh_notice = format!("Export failed: {err}");
            }
        }
        cx.notify();
    }

    pub fn push_active_api_secret_to_github(&mut self, cx: &mut Context<Self>) {
        let key = self.api_key.trim().to_string();
        if key.is_empty() {
            self.automation_gh_notice = self
                .tr(
                    "当前没有可用的 API Key，无法同步到仓库 Secret",
                    "No active API key configured to sync to GitHub Secrets",
                )
                .into();
            cx.notify();
            return;
        }
        let base = self.api_base.trim().to_string();
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.automation_gh_notice = self
            .tr(
                "正在通过 gh secret set 上传 CODEX_API_KEY / CODEX_API_BASE...",
                "Uploading CODEX_API_KEY / CODEX_API_BASE via gh secret set...",
            )
            .into();
        let worker = self.runtime.spawn_blocking(move || -> anyhow::Result<()> {
            pi_agent_core::github_actions::set_github_repo_secret(
                &ws,
                &proxy,
                "CODEX_API_KEY",
                &key,
            )?;
            if !base.is_empty() {
                pi_agent_core::github_actions::set_github_repo_secret(
                    &ws,
                    &proxy,
                    "CODEX_API_BASE",
                    &base,
                )?;
            }
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.automation_gh_notice = this
                            .tr(
                                "已成功写入仓库 Secret：CODEX_API_KEY 与 CODEX_API_BASE",
                                "Successfully updated repo secrets: CODEX_API_KEY & CODEX_API_BASE",
                            )
                            .into();
                    }
                    Ok(Err(err)) => this.automation_gh_notice = format!("Secret upload failed: {err}"),
                    Err(err) => this.automation_gh_notice = format!("Secret task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Optional Plugin System & Self-Hosted Remote Sandbox ─────────────────

    pub fn remote_sandbox_plugin_enabled(&self) -> bool {
        self.preferences
            .installed_plugins
            .iter()
            .any(|p| p.id == pi_agent_core::REMOTE_SANDBOX_PLUGIN_ID && p.enabled)
    }

    pub fn install_optional_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let Some(item) = pi_agent_core::builtin_plugin_catalog()
            .into_iter()
            .find(|p| p.id == plugin_id)
        else {
            return;
        };
        let proxy = self.preferences.proxy.clone();
        let root = pi_agent_core::remote_sandbox::default_plugins_root();
        self.remote_busy = true;
        self.remote_notice = self
            .tr("正在下载并安装插件...", "Installing plugin package...")
            .into();
        let worker = self.runtime.spawn(async move {
            pi_agent_core::remote_sandbox::install_plugin_package(&item, &root, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.remote_busy = false;
                match res {
                    Ok(Ok(installed)) => {
                        this.preferences
                            .installed_plugins
                            .retain(|p| p.id != installed.id);
                        this.preferences.installed_plugins.push(installed);
                        this.schedule_save(cx);
                        this.remote_notice = this
                            .tr(
                                "插件已安装并启用！请启动 codex-sandbox-daemon 服务端并测试连接。",
                                "Plugin installed & enabled! Start codex-sandbox-daemon server and test connection.",
                            )
                            .into();
                    }
                    Ok(Err(err)) => this.remote_notice = format!("Plugin install failed: {err}"),
                    Err(err) => this.remote_notice = format!("Plugin install error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_optional_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self
            .preferences
            .installed_plugins
            .iter_mut()
            .find(|p| p.id == plugin_id)
        {
            entry.enabled = !entry.enabled;
            self.schedule_save(cx);
        }
        cx.notify();
    }

    pub fn uninstall_optional_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let _ = pi_agent_core::remote_sandbox::uninstall_plugin_package(
            plugin_id,
            &pi_agent_core::remote_sandbox::default_plugins_root(),
        );
        self.preferences
            .installed_plugins
            .retain(|p| p.id != plugin_id);
        self.remote_sandboxes.clear();
        self.schedule_save(cx);
        self.remote_notice = self.tr("插件已卸载", "Plugin uninstalled").into();
        cx.notify();
    }

    pub fn save_remote_sandbox_settings(&mut self, cx: &mut Context<Self>) {
        let ep = self.remote_endpoint_input.read(cx).value().trim().to_string();
        if !ep.is_empty() {
            self.preferences.remote_sandbox.endpoint_url = ep;
        }
        let img = self.remote_image_input.read(cx).value().trim().to_string();
        if !img.is_empty() {
            self.preferences.remote_sandbox.default_image = img;
        }
        let tok = self.remote_token_input.read(cx).value().trim().to_string();
        if !tok.is_empty() {
            let store = CredentialStore::new(CredentialStore::default_path());
            if let Err(err) = store.save_named_secret("remote_sandbox_token", &tok) {
                self.remote_notice = format!("Failed to save token: {err}");
                cx.notify();
                return;
            }
        }
        self.schedule_save(cx);
        self.remote_notice = self
            .tr("远程沙箱配置已保存", "Remote sandbox configuration saved")
            .into();
        cx.notify();
    }

    pub fn toggle_remote_sandbox_network(&mut self, cx: &mut Context<Self>) {
        self.preferences.remote_sandbox.allow_network =
            !self.preferences.remote_sandbox.allow_network;
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn current_remote_sandbox_client(&self, cx: &App) -> anyhow::Result<pi_agent_core::RemoteSandboxClient> {
        let typed_ep = self.remote_endpoint_input.read(cx).value().trim().to_string();
        let endpoint = if typed_ep.is_empty() {
            self.preferences.remote_sandbox.endpoint_url.clone()
        } else {
            typed_ep
        };
        let typed_tok = self.remote_token_input.read(cx).value().trim().to_string();
        let token = if !typed_tok.is_empty() {
            typed_tok
        } else {
            CredentialStore::new(CredentialStore::default_path())
                .get_named_secret("remote_sandbox_token")
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        pi_agent_core::RemoteSandboxClient::new(endpoint, token, &self.preferences.proxy)
    }

    pub fn test_remote_sandbox_connection(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.remote_notice = err.to_string();
                cx.notify();
                return;
            }
        };
        self.remote_busy = true;
        self.remote_notice = self
            .tr("正在连接远程沙箱服务端...", "Connecting to codex-sandbox-daemon...")
            .into();
        let worker = self.runtime.spawn(async move {
            let health = client.health().await?;
            let sandboxes = client.list_sandboxes().await.unwrap_or_default();
            Ok::<_, anyhow::Error>((health, sandboxes))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.remote_busy = false;
                match res {
                    Ok(Ok((health, sandboxes))) => {
                        this.remote_sandboxes = sandboxes;
                        let rt = health
                            .get("runtime")
                            .and_then(|v| v.as_str())
                            .unwrap_or("ok");
                        this.remote_notice = if this.language == Language::Chinese {
                            format!(
                                "连接成功（后端 runtime: {rt}，活跃容器 {} 个）",
                                this.remote_sandboxes.len()
                            )
                        } else {
                            format!(
                                "Connected (runtime: {rt}, {} active sandbox(es))",
                                this.remote_sandboxes.len()
                            )
                        };
                    }
                    Ok(Err(err)) => this.remote_notice = format!("Connection failed: {err}"),
                    Err(err) => this.remote_notice = format!("Connection error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn refresh_remote_sandboxes(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.remote_notice = err.to_string();
                cx.notify();
                return;
            }
        };
        self.remote_busy = true;
        let worker = self.runtime.spawn(async move { client.list_sandboxes().await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.remote_busy = false;
                match res {
                    Ok(Ok(list)) => this.remote_sandboxes = list,
                    Ok(Err(err)) => this.remote_notice = err.to_string(),
                    Err(err) => this.remote_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn new_remote_sandbox_conversation(
        &mut self,
        repo_override: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.remote_sandbox_plugin_enabled() {
            self.remote_notice = self
                .tr(
                    "请先在设置中安装并启用远程沙箱插件",
                    "Install and enable the Remote Sandbox plugin in Settings first",
                )
                .into();
            cx.notify();
            return;
        }
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
                return;
            }
        };
        let typed_repo = self.remote_repo_input.read(cx).value().trim().to_string();
        let ws = self.active_workspace_dir();
        let explicit_repo = repo_override
            .filter(|s| !s.trim().is_empty())
            .or_else(|| (!typed_repo.is_empty()).then_some(typed_repo));
        let branch = "main".to_string();
        let image = self.preferences.remote_sandbox.default_image.clone();
        let allow_network = self.preferences.remote_sandbox.allow_network;
        let memory_limit_mb = self.preferences.remote_sandbox.memory_limit_mb;
        let cpu_limit = self.preferences.remote_sandbox.cpu_limit.clone();
        let endpoint = self.preferences.remote_sandbox.endpoint_url.clone();
        self.remote_busy = true;
        self.status_message = self
            .tr("正在远端创建容器沙箱...", "Creating remote sandbox container...")
            .into();
        let worker = self.runtime.spawn(async move {
            let repo_url = match explicit_repo {
                Some(r) => r,
                None => tokio::task::spawn_blocking(move || {
                    std::process::Command::new("git")
                        .args(["remote", "get-url", "origin"])
                        .current_dir(&ws)
                        .output()
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_default()
                })
                .await
                .unwrap_or_default(),
            };
            let req = pi_agent_core::CreateRemoteSandboxRequest {
                repo_url,
                branch,
                image,
                allow_network,
                memory_limit_mb,
                cpu_limit,
            };
            client.create_sandbox(req).await
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.remote_busy = false;
                    match res {
                        Ok(Ok(info)) => {
                            this.new_conversation(window, cx);
                            this.session.remote_sandbox_id = Some(info.id.clone());
                            this.session.remote_sandbox_endpoint = Some(endpoint);
                            this.session.title = if this.language == Language::Chinese {
                                format!("远程容器 ({})", info.id.chars().take(8).collect::<String>())
                            } else {
                                format!("Remote ({})", info.id.chars().take(8).collect::<String>())
                            };
                            this.persist_active_session();
                            this.refresh_remote_sandboxes(cx);
                            this.status_message = if this.language == Language::Chinese {
                                format!("已连接远程沙箱容器：{}", info.id)
                            } else {
                                format!("Attached remote sandbox: {}", info.id)
                            };
                        }
                        Ok(Err(err)) => {
                            this.remote_notice = format!("Create sandbox failed: {err}");
                            this.run_error = Some(this.remote_notice.clone());
                        }
                        Err(err) => {
                            this.remote_notice = format!("Create sandbox error: {err}");
                            this.run_error = Some(this.remote_notice.clone());
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn destroy_remote_sandbox_entry(&mut self, sandbox_id: String, cx: &mut Context<Self>) {
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.remote_notice = err.to_string();
                cx.notify();
                return;
            }
        };
        let sid = sandbox_id.clone();
        self.remote_busy = true;
        let worker = self.runtime.spawn(async move { client.destroy_sandbox(&sid).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.remote_busy = false;
                match res {
                    Ok(Ok(())) => {
                        if this.session.remote_sandbox_id.as_deref() == Some(sandbox_id.as_str()) {
                            this.session.remote_sandbox_id = None;
                            this.session.remote_sandbox_endpoint = None;
                            this.persist_active_session();
                        }
                        this.refresh_remote_sandboxes(cx);
                    }
                    Ok(Err(err)) => this.remote_notice = err.to_string(),
                    Err(err) => this.remote_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Live Pop-out Parallel Threads ───────────────────────────────────────

    pub(crate) fn live_thread_signature(&self, session_id: &str) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let sess = if self.session.id == session_id {
            &self.session
        } else {
            self.session_history.get(session_id)?
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        sess.title.hash(&mut h);
        sess.messages.len().hash(&mut h);
        if let Some(last) = sess.messages.last() {
            last.id.hash(&mut h);
            last.content.len().hash(&mut h);
        }
        self.is_session_executing(session_id).hash(&mut h);
        Some(h.finish())
    }

    pub(crate) fn live_thread_snapshot(
        &self,
        session_id: &str,
    ) -> Option<(String, Vec<pi_agent_core::Message>, bool)> {
        let sess = if self.session.id == session_id {
            &self.session
        } else {
            self.session_history.get(session_id)?
        };
        Some((
            sess.title.clone(),
            sess.messages.clone(),
            self.is_session_executing(session_id),
        ))
    }

    pub fn popout_session_live(&mut self, session_id: String, cx: &mut Context<Self>) {
        let _ = self.ensure_session_loaded(&session_id);
        let Some((title, messages, running)) = self.live_thread_snapshot(&session_id) else {
            return;
        };
        let app = cx.entity().downgrade();
        crate::popout_window::open_popout_thread_live(
            app,
            session_id,
            title,
            messages,
            running,
            self.language,
            cx,
        );
    }

    // ── Remote File Preview & Pinned Context Files ──────────────────────────

    pub fn open_remote_file_preview(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let Some(sid) = self.session.remote_sandbox_id.clone() else {
            self.open_file_preview(rel_path, cx);
            return;
        };
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.review_action_notice = err.to_string();
                cx.notify();
                return;
            }
        };
        let req_path = rel_path.clone();
        self.remote_file_preview_loading = true;
        self.selected_preview_file = Some(rel_path.clone());
        let worker = self.runtime.spawn(async move { client.read_file(&sid, &req_path).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.remote_file_preview_loading = false;
                match res {
                    Ok(Ok(text)) => {
                        this.selected_preview_file = Some(rel_path);
                        this.preview_file_content = text;
                        this.preview_line_start = None;
                        this.preview_line_end = None;
                        this.right_panel_tab = RightPanelTab::Files;
                        this.review_visible = true;
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_pin_workspace_file(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let clean = rel_path.trim().to_string();
        if clean.is_empty() {
            return;
        }
        if let Some(pos) = self
            .project_overrides
            .pinned_files
            .iter()
            .position(|p| p == &clean)
        {
            self.project_overrides.pinned_files.remove(pos);
        } else {
            self.project_overrides.pinned_files.push(clean);
        }
        self.schedule_save(cx);
        cx.notify();
    }

    // ── GitHub Releases Auto-Updater ────────────────────────────────────────

    pub fn save_update_repo(&mut self, cx: &mut Context<Self>) {
        self.preferences.update_repo = self.update_repo_input.read(cx).value().trim().to_string();
        self.schedule_save(cx);
        self.update_notice = self
            .tr("更新源仓库已保存", "Release repository saved")
            .into();
        cx.notify();
    }

    pub fn toggle_auto_check_updates(&mut self, cx: &mut Context<Self>) {
        self.preferences.auto_check_updates = !self.preferences.auto_check_updates;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn check_for_updates_now(&mut self, cx: &mut Context<Self>) {
        if self.update_checking {
            return;
        }
        let typed = self.update_repo_input.read(cx).value().trim().to_string();
        let repo = if !typed.is_empty() {
            self.preferences.update_repo = typed.clone();
            self.schedule_save(cx);
            typed
        } else {
            self.preferences.update_repo.trim().to_string()
        };
        if repo.is_empty() {
            self.update_notice = self
                .tr(
                    "请先填写 GitHub Releases 仓库（格式 owner/repo）",
                    "Enter a GitHub Releases repo (owner/repo) first",
                )
                .into();
            cx.notify();
            return;
        }
        let proxy = self.preferences.proxy.clone();
        let current = env!("CARGO_PKG_VERSION").to_string();
        self.update_checking = true;
        self.update_notice = self
            .tr("正在检查 GitHub Releases 最新版本...", "Checking GitHub Releases...")
            .into();
        let worker = self.runtime.spawn(async move {
            pi_agent_core::updater::check_github_release(&repo, &current, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.update_checking = false;
                match res {
                    Ok(Ok(info)) => {
                        this.update_notice = if info.has_update {
                            if this.language == Language::Chinese {
                                format!(
                                    "发现新版本 {}（当前 v{}）",
                                    info.latest_version, info.current_version
                                )
                            } else {
                                format!(
                                    "Update available: {} (current v{})",
                                    info.latest_version, info.current_version
                                )
                            }
                        } else if this.language == Language::Chinese {
                            format!("当前已是最新版本 (v{})", info.current_version)
                        } else {
                            format!("Already on the latest version (v{})", info.current_version)
                        };
                        this.update_info = Some(info);
                    }
                    Ok(Err(err)) => this.update_notice = format!("Update check failed: {err}"),
                    Err(err) => this.update_notice = format!("Update task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn download_available_update(&mut self, cx: &mut Context<Self>) {
        if self.update_downloading {
            return;
        }
        let Some(info) = self.update_info.clone() else {
            return;
        };
        let Some(asset) = info.matched_asset else {
            if !info.release_url.is_empty() {
                let _ = crate::execution::open_external_url(&info.release_url);
            }
            return;
        };
        let checksum = info.checksum_asset;
        let proxy = self.preferences.proxy.clone();
        let dest = pi_agent_core::updater::default_updates_download_dir();
        self.update_downloading = true;
        self.update_notice = if self.language == Language::Chinese {
            format!("正在下载安装包 {}（含 SHA-256 校验）...", asset.name)
        } else {
            format!("Downloading {} (with SHA-256 verification)...", asset.name)
        };
        let worker = self.runtime.spawn(async move {
            pi_agent_core::updater::download_release_asset(
                &asset,
                checksum.as_ref(),
                &dest,
                &proxy,
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.update_downloading = false;
                match res {
                    Ok(Ok(path)) => {
                        this.update_notice = if this.language == Language::Chinese {
                            format!("下载并校验完成：{}", path.display())
                        } else {
                            format!("Downloaded & verified: {}", path.display())
                        };
                        this.update_downloaded_path = Some(path);
                    }
                    Ok(Err(err)) => this.update_notice = format!("Download failed: {err}"),
                    Err(err) => this.update_notice = format!("Download error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_downloaded_update(&mut self, _cx: &mut Context<Self>) {
        let Some(path) = self.update_downloaded_path.clone() else {
            return;
        };
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("open").arg(&path).spawn();
        }
        #[cfg(target_os = "windows")]
        {
            let _ = std::process::Command::new("explorer").arg(&path).spawn();
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
        }
    }

    // ── Multi-Root Coordinated Workspaces ───────────────────────────────────

    pub fn add_additional_workspace_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.extra_repo_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let pb = PathBuf::from(&raw);
        if !pb.exists() || !pb.is_dir() {
            self.multi_root_notice = self
                .tr("目录不存在，请填写有效的本地仓库路径", "Directory does not exist")
                .into();
            cx.notify();
            return;
        }
        let canonical = std::fs::canonicalize(&pb)
            .unwrap_or(pb)
            .to_string_lossy()
            .into_owned();
        if !self
            .project_overrides
            .additional_workspaces
            .contains(&canonical)
        {
            self.project_overrides.additional_workspaces.push(canonical);
            self.schedule_save(cx);
        }
        self.extra_repo_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.refresh_multi_root_statuses(cx);
    }

    pub fn remove_additional_workspace(&mut self, root_str: &str, cx: &mut Context<Self>) {
        self.project_overrides
            .additional_workspaces
            .retain(|p| p != root_str);
        self.schedule_save(cx);
        self.refresh_multi_root_statuses(cx);
    }

    pub fn refresh_multi_root_statuses(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        self.multi_root_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::multi_root::inspect_additional_repos(&roots)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.multi_root_busy = false;
                if let Ok(statuses) = res {
                    this.multi_root_statuses = statuses;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn batch_commit_multi_root_repos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.multi_root_busy {
            return;
        }
        let msg = self.review_commit_input.read(cx).value().trim().to_string();
        if msg.is_empty() {
            self.multi_root_notice = self
                .tr("请先在右侧 Commit 输入框填写提交说明", "Enter a commit message first")
                .into();
            cx.notify();
            return;
        }
        let mut roots = vec![self.active_workspace_dir()];
        for extra in &self.project_overrides.additional_workspaces {
            let p = PathBuf::from(extra);
            if !roots.contains(&p) {
                roots.push(p);
            }
        }
        self.multi_root_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::multi_root::batch_commit_repositories(&roots, &msg)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.multi_root_busy = false;
                    if let Ok(outcomes) = res {
                        let ok_count = outcomes.iter().filter(|(_, r)| r.is_ok()).count();
                        let fail_count = outcomes.len().saturating_sub(ok_count);
                        this.multi_root_notice = format!(
                            "{}: {} ok, {} failed",
                            this.tr("批量提交完成", "Batch commit complete"),
                            ok_count,
                            fail_count
                        );
                        if fail_count == 0 {
                            this.review_commit_input
                                .update(cx, |i, cx| i.clean(window, cx));
                        }
                        this.refresh_multi_root_statuses(cx);
                        this.refresh_review(cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    // ── Local @doc Web Documentation Cache ──────────────────────────────────

    pub fn fetch_and_cache_doc_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc_cache_busy {
            return;
        }
        let url = self.doc_url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            return;
        }
        let slug_val = self.doc_slug_input.read(cx).value().trim().to_string();
        let slug_hint = (!slug_val.is_empty()).then_some(slug_val);
        let dir = pi_agent_core::default_docs_cache_dir();
        let proxy = self.preferences.proxy.clone();
        self.doc_cache_busy = true;
        self.doc_cache_notice = self
            .tr("正在抓取并缓存文档页面...", "Fetching & caching documentation...")
            .into();
        let worker = self.runtime.spawn(async move {
            pi_agent_core::doc_cache::fetch_and_cache_doc(
                &url,
                slug_hint.as_deref(),
                &dir,
                &proxy,
            )
            .await
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.doc_cache_busy = false;
                    match res {
                        Ok(Ok(entry)) => {
                            this.doc_url_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.doc_slug_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.cached_docs = pi_agent_core::doc_cache::list_cached_docs(
                                &pi_agent_core::default_docs_cache_dir(),
                            );
                            this.doc_cache_notice = format!(
                                "{} @doc:{} ({} chars)",
                                this.tr("已缓存文档", "Cached doc"),
                                entry.slug,
                                entry.char_count
                            );
                        }
                        Ok(Err(err)) => this.doc_cache_notice = format!("Doc fetch failed: {err}"),
                        Err(err) => this.doc_cache_notice = format!("Doc task error: {err}"),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn delete_cached_doc_entry(&mut self, slug: &str, cx: &mut Context<Self>) {
        let dir = pi_agent_core::default_docs_cache_dir();
        let _ = pi_agent_core::doc_cache::delete_cached_doc(&dir, slug);
        self.cached_docs = pi_agent_core::doc_cache::list_cached_docs(&dir);
        cx.notify();
    }

    // ── Git Merge Conflict Resolution ──────────────────────────────────────

    pub fn resolve_conflict_file_action(
        &mut self,
        rel_path: String,
        take_ours: bool,
        cx: &mut Context<Self>,
    ) {
        if self.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            crate::review::resolve_file_conflicts(&ws, &rel_path, take_ours).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(())) => {
                        this.review_action_notice = this
                            .tr("已解决并暂存冲突文件", "Resolved & staged conflicted file")
                            .into();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn ask_agent_resolve_conflicts(&mut self, cx: &mut Context<Self>) {
        if self.review.conflicts.is_empty() || self.is_executing {
            return;
        }
        let ws = self.active_workspace_dir();
        let mut details = Vec::new();
        for rel in &self.review.conflicts {
            let hunk_count = std::fs::read_to_string(ws.join(rel))
                .map(|raw| crate::review::parse_conflict_hunks(&raw).len())
                .unwrap_or(0);
            details.push(format!("- {rel} ({hunk_count} conflict hunk(s))"));
        }
        let files = details.join("\n");
        let prompt = format!(
            "There are unresolved Git merge conflicts in the workspace:\n{files}\n\nInspect all conflict markers (`<<<<<<<`, `=======`, `>>>>>>>`), resolve them preserving both intents cleanly, remove all conflict markers, stage the resolved files, and run relevant tests to verify."
        );
        self.submit_prompt(prompt, cx);
    }

    // ── Workspace Full-Text Code Search ─────────────────────────────────────

    pub fn toggle_ws_search_regex(&mut self, cx: &mut Context<Self>) {
        self.ws_search_regex = !self.ws_search_regex;
        cx.notify();
    }

    pub fn toggle_ws_search_case(&mut self, cx: &mut Context<Self>) {
        self.ws_search_case = !self.ws_search_case;
        cx.notify();
    }

    pub fn toggle_ws_search_hybrid(&mut self, cx: &mut Context<Self>) {
        self.ws_search_hybrid = !self.ws_search_hybrid;
        cx.notify();
    }

    pub fn reindex_workspace_action(&mut self, cx: &mut Context<Self>) {
        if self.ws_search_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.ws_search_busy = true;
        self.ws_search_notice = self.tr("正在增量重建索引...", "Reindexing codebase...").into();
        let worker = self.runtime.spawn(async move {
            let ws_sync = ws.clone();
            let mut idx = tokio::task::spawn_blocking(move || -> anyhow::Result<(pi_agent_core::CodebaseIndex, pi_agent_core::IndexSyncStats)> {
                let mut idx = pi_agent_core::CodebaseIndex::open_for_workspace(&ws_sync)?;
                let stats = idx.sync_workspace(&ws_sync)?;
                Ok((idx, stats))
            })
            .await??;
            if let Some(cfg) = pi_agent_core::EmbeddingConfig::from_environment() {
                let _ = idx.0.embed_missing_chunks(&cfg, 64).await;
            }
            Ok::<_, anyhow::Error>(idx.1)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_search_busy = false;
                match res {
                    Ok(Ok(stats)) => {
                        this.ws_search_notice = if this.language == Language::Chinese {
                            format!(
                                "索引完成：扫描 {} 文件，更新 {}，分块 {}",
                                stats.files_scanned, stats.files_indexed, stats.total_chunks
                            )
                        } else {
                            format!(
                                "Indexed {} files ({} updated, {} chunks)",
                                stats.files_scanned, stats.files_indexed, stats.total_chunks
                            )
                        };
                        this.ws_index_stats = Some(stats);
                    }
                    Ok(Err(err)) => this.ws_search_notice = err.to_string(),
                    Err(err) => this.ws_search_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn run_workspace_search(&mut self, cx: &mut Context<Self>) {
        if self.ws_search_busy {
            return;
        }
        let query = self.ws_search_query_input.read(cx).value().trim().to_string();
        if query.is_empty() {
            self.ws_search_results.clear();
            self.ws_hybrid_results.clear();
            cx.notify();
            return;
        }
        let path_filter = self.ws_search_path_input.read(cx).value().trim().to_string();
        let use_regex = self.ws_search_regex;
        let case_sensitive = self.ws_search_case;
        let use_hybrid = self.ws_search_hybrid;
        let ws = self.active_workspace_dir();
        self.ws_search_busy = true;
        self.ws_search_notice.clear();
        if use_hybrid {
            let worker = self.runtime.spawn(async move {
                let ws_sync = ws.clone();
                let (mut idx, stats) = tokio::task::spawn_blocking(move || -> anyhow::Result<(pi_agent_core::CodebaseIndex, pi_agent_core::IndexSyncStats)> {
                    let mut idx = pi_agent_core::CodebaseIndex::open_for_workspace(&ws_sync)?;
                    let stats = idx.sync_workspace(&ws_sync)?;
                    Ok((idx, stats))
                })
                .await??;
                let embed_cfg = pi_agent_core::EmbeddingConfig::from_environment();
                if let Some(cfg) = &embed_cfg {
                    let _ = idx.embed_missing_chunks(cfg, 32).await;
                }
                let mut hits = idx.search_hybrid(&query, 40, embed_cfg.as_ref()).await;
                if !path_filter.is_empty() {
                    let pf = path_filter.to_lowercase();
                    hits.retain(|h| h.rel_path.to_lowercase().contains(&pf));
                }
                Ok::<_, anyhow::Error>((stats, hits))
            });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    this.ws_search_busy = false;
                    match res {
                        Ok(Ok((stats, hits))) => {
                            this.ws_index_stats = Some(stats);
                            this.ws_search_notice = if this.language == Language::Chinese {
                                format!("混合索引命中 {} 个代码块", hits.len())
                            } else {
                                format!("Hybrid index returned {} chunk(s)", hits.len())
                            };
                            this.ws_hybrid_results = hits;
                            this.ws_search_results.clear();
                        }
                        Ok(Err(err)) => this.ws_search_notice = err.to_string(),
                        Err(err) => this.ws_search_notice = err.to_string(),
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::workspace_search::search_workspace_text(
                &ws,
                &query,
                use_regex,
                case_sensitive,
                &path_filter,
                150,
            )
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_search_busy = false;
                match res {
                    Ok(Ok(hits)) => {
                        this.ws_search_notice = if this.language == Language::Chinese {
                            format!("找到 {} 处匹配", hits.len())
                        } else {
                            format!("Found {} match(es)", hits.len())
                        };
                        this.ws_search_results = hits;
                        this.ws_hybrid_results.clear();
                    }
                    Ok(Err(err)) => this.ws_search_notice = err.to_string(),
                    Err(err) => this.ws_search_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Custom Slash Prompt Templates ───────────────────────────────────────

    pub fn refresh_custom_prompts(&mut self) {
        self.custom_prompts = pi_agent_core::custom_prompts::discover_custom_prompts(
            &self.workspace_dir,
            pi_agent_core::workspace_context::user_home_dir().as_deref(),
        );
    }

    pub fn save_custom_prompt_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.prompt_name_input.read(cx).value().trim().to_string();
        let desc = self.prompt_desc_input.read(cx).value().trim().to_string();
        let body = self.prompt_body_input.read(cx).value().to_string();
        match pi_agent_core::custom_prompts::save_custom_prompt(
            &self.workspace_dir,
            &name,
            &desc,
            &body,
        ) {
            Ok(path) => {
                self.prompt_name_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.prompt_desc_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.prompt_body_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.refresh_custom_prompts();
                self.prompt_notice = format!("Saved prompt template: {}", path.display());
            }
            Err(err) => self.prompt_notice = err.to_string(),
        }
        cx.notify();
    }

    pub fn delete_custom_prompt_entry(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let _ = pi_agent_core::custom_prompts::delete_custom_prompt(&path);
        self.refresh_custom_prompts();
        cx.notify();
    }

    pub fn toggle_prompt_library(&mut self, cx: &mut Context<Self>) {
        self.prompt_library_open = !self.prompt_library_open;
        if self.prompt_library_open {
            self.refresh_custom_prompts();
        }
        cx.notify();
    }

    pub fn select_prompt_library_template(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tmpl) = self.custom_prompts.get(idx).cloned() else {
            return;
        };
        self.prompt_selected_idx = Some(idx);
        let vars = pi_agent_core::extract_template_variables(&tmpl.body);
        self.prompt_var_inputs = vars
            .into_iter()
            .map(|name| {
                let ph = name.clone();
                let entity = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
                (name, entity)
            })
            .collect();
        cx.notify();
    }

    pub fn insert_selected_prompt_template(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.prompt_selected_idx else {
            return;
        };
        let Some(tmpl) = self.custom_prompts.get(idx).cloned() else {
            return;
        };
        let mut values = std::collections::HashMap::new();
        for (name, input) in &self.prompt_var_inputs {
            values.insert(name.clone(), input.read(cx).value().to_string());
        }
        let rendered = pi_agent_core::render_prompt_template(&tmpl.body, &values);
        let current = self.input_state.read(cx).value().to_string();
        let next = if current.trim().is_empty() {
            rendered
        } else {
            format!("{}\n\n{}", current.trim_end(), rendered)
        };
        self.input_state.update(cx, |i, cx| {
            i.set_value(next.clone(), window, cx);
            i.focus(window, cx);
        });
        self.drafts.insert(self.session.id.clone(), next);
        self.prompt_library_open = false;
        cx.notify();
    }

    pub fn save_composer_as_team_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let body = self.input_state.read(cx).value().to_string();
        let name = self.prompt_new_name_input.read(cx).value().trim().to_string();
        let desc = self.prompt_new_desc_input.read(cx).value().trim().to_string();
        if name.is_empty() || body.trim().is_empty() {
            self.prompt_notice = self
                .tr(
                    "请输入模板名称并确保输入框中有提示词内容",
                    "Enter a template name and non-empty composer text first",
                )
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        match pi_agent_core::save_workspace_prompt_template(&ws, &name, &desc, &body) {
            Ok(path) => {
                self.prompt_new_name_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.prompt_new_desc_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.refresh_custom_prompts();
                self.prompt_notice = if self.language == Language::Chinese {
                    format!("已保存团队模板至 {}", path.display())
                } else {
                    format!("Saved team prompt to {}", path.display())
                };
            }
            Err(err) => {
                self.prompt_notice = err.to_string();
            }
        }
        cx.notify();
    }

    // ── Subagent Profile Editor ─────────────────────────────────────────────

    pub fn save_subagent_profile_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.subagent_name_input.read(cx).value().trim().to_string();
        let desc = self.subagent_desc_input.read(cx).value().trim().to_string();
        let tools_raw = self.subagent_tools_input.read(cx).value().to_string();
        let tools: Vec<String> = tools_raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let prompt = self.subagent_prompt_input.read(cx).value().to_string();
        match pi_agent_core::workspace_context::save_subagent_profile(
            &self.workspace_dir,
            &name,
            &desc,
            &prompt,
            &tools,
            Some(12),
        ) {
            Ok(path) => {
                self.subagent_name_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.subagent_desc_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.subagent_tools_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.subagent_prompt_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.subagent_notice = format!("Saved subagent: {}", path.display());
            }
            Err(err) => self.subagent_notice = err.to_string(),
        }
        cx.notify();
    }

    pub fn delete_subagent_profile_entry(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let _ = pi_agent_core::workspace_context::delete_subagent_profile(&path);
        cx.notify();
    }

    // ── GitHub Actions Run Dispatch & Fix ───────────────────────────────────

    pub fn trigger_gh_workflow_action(&mut self, workflow_name: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh_actions_notice = format!("Dispatching {workflow_name}...");
        let worker = self.runtime.spawn_blocking(move || {
            github::trigger_workflow_dispatch(&ws, &workflow_name, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(_)) => {
                        this.gh_actions_notice = this
                            .tr("已触发 GitHub Actions 工作流", "Workflow dispatch triggered")
                            .into();
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh_actions_notice = format!("Dispatch failed: {err}"),
                    Err(err) => this.gh_actions_notice = format!("Dispatch error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn fix_failed_workflow_run(&mut self, run: github::GhWorkflowRun, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let run_id = run.database_id;
        self.gh_actions_notice = format!("Fetching failed logs for run #{run_id}...");
        let worker = self.runtime.spawn_blocking(move || {
            github::fetch_workflow_run_failed_logs(&ws, run_id, &proxy).unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh_actions_notice.clear();
                let logs = res.unwrap_or_default();
                let prompt = format!(
                    "Fix failed GitHub Actions workflow `{}` (run #{}, branch `{}`):\nURL: {}\n\n### Failed Logs:\n```text\n{}\n```\n\nIdentify the root cause, fix the code or workflow, and run local verification.",
                    run.workflow_name, run_id, run.head_branch, run.url, logs.trim()
                );
                this.submit_prompt(prompt, cx);
            });
        })
        .detach();
        cx.notify();
    }

    // ── Local Voice / Whisper Model Downloader & TTS ────────────────────────

    pub(crate) fn effective_voice_config(&self) -> crate::voice_input::VoiceInputConfig {
        let mut cfg = crate::voice_input::VoiceInputConfig::from_environment();
        if !self.preferences.voice_cli_path.trim().is_empty() {
            cfg.binary_path = PathBuf::from(self.preferences.voice_cli_path.trim());
        }
        if !self.preferences.voice_model_path.trim().is_empty() {
            cfg.model_path = Some(PathBuf::from(self.preferences.voice_model_path.trim()));
        }
        if !self.preferences.voice_language.trim().is_empty() {
            cfg.language = self.preferences.voice_language.trim().to_string();
        }
        cfg
    }

    pub fn apply_voice_preferences(&mut self) {
        let cfg = self.effective_voice_config();
        self.whisper_status = crate::voice_input::detect_whisper_cli(&cfg.binary_path);
        self.voice_input.update_config(cfg);
    }

    pub fn save_voice_settings(&mut self, cx: &mut Context<Self>) {
        self.preferences.voice_cli_path =
            self.voice_cli_input.read(cx).value().trim().to_string();
        self.preferences.voice_model_path =
            self.voice_model_input.read(cx).value().trim().to_string();
        let lang = self.voice_lang_input.read(cx).value().trim().to_string();
        self.preferences.voice_language = if lang.is_empty() { "auto".into() } else { lang };
        self.apply_voice_preferences();
        self.schedule_save(cx);
        self.voice_notice = self
            .tr("语音与 Whisper 配置已保存", "Voice & Whisper settings saved")
            .into();
        cx.notify();
    }

    pub fn toggle_tts_on_completion(&mut self, cx: &mut Context<Self>) {
        self.preferences.tts_on_completion = !self.preferences.tts_on_completion;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn download_whisper_model_preset(
        &mut self,
        preset_id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.voice_download_busy {
            return;
        }
        let dir = pi_agent_core::voice_models::default_whisper_models_dir();
        let proxy = self.preferences.proxy.clone();
        self.voice_download_busy = true;
        self.voice_notice = format!("Downloading Whisper model ({preset_id})...");
        let worker = self.runtime.spawn(async move {
            pi_agent_core::voice_models::download_whisper_model(preset_id, &dir, &proxy).await
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.voice_download_busy = false;
                    match res {
                        Ok(Ok(path)) => {
                            let path_str = path.to_string_lossy().into_owned();
                            this.preferences.voice_model_path = path_str.clone();
                            this.voice_model_input
                                .update(cx, |i, cx| i.set_value(path_str.clone(), window, cx));
                            this.apply_voice_preferences();
                            this.schedule_save(cx);
                            this.voice_notice = format!("Model ready: {path_str}");
                        }
                        Ok(Err(err)) => this.voice_notice = format!("Download failed: {err}"),
                        Err(err) => this.voice_notice = format!("Download error: {err}"),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    // ── Custom Shortcuts ────────────────────────────────────────────────────

    pub fn cycle_shortcut_action(&mut self, cx: &mut Context<Self>) {
        let choices = shortcut_action_choices(self.language == Language::Chinese);
        let idx = choices
            .iter()
            .position(|(k, _)| *k == self.shortcut_action_selected)
            .map(|i| (i + 1) % choices.len())
            .unwrap_or(0);
        self.shortcut_action_selected = choices[idx].0.into();
        cx.notify();
    }

    pub fn save_shortcut_override(&mut self, cx: &mut Context<Self>) {
        let combo = self.shortcut_key_input.read(cx).value().trim().to_string();
        if combo.is_empty() {
            return;
        }
        let key = self.shortcut_action_selected.clone();
        self.preferences
            .keybinding_overrides
            .insert(key.clone(), combo.clone());
        apply_custom_keybindings(&self.preferences.keybinding_overrides, cx);
        self.schedule_save(cx);
        self.shortcut_notice = format!("Bound {key} -> {combo}");
        cx.notify();
    }

    pub fn reset_shortcut_overrides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.keybinding_overrides.clear();
        self.shortcut_key_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        bind_keys(cx);
        self.schedule_save(cx);
        self.shortcut_notice = self
            .tr("已恢复默认快捷键（重启窗口后完整清理）", "Reset to default shortcuts")
            .into();
        cx.notify();
    }

    // ── IDE Open-at-Line & File Quick-Edit ──────────────────────────────────

    pub fn toggle_preview_edit_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_preview_file.is_none() {
            return;
        }
        self.preview_edit_mode = !self.preview_edit_mode;
        self.preview_save_notice.clear();
        if self.preview_edit_mode {
            let content = self.preview_file_content.clone();
            self.preview_edit_input
                .update(cx, |i, cx| i.set_value(content, window, cx));
        }
        cx.notify();
    }

    pub fn save_preview_file_edit(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.selected_preview_file.clone() else {
            return;
        };
        let ws = self.active_workspace_dir();
        let Some(safe) = crate::review::workspace_relative_path(&ws, &rel) else {
            self.preview_save_notice = "Invalid path".into();
            cx.notify();
            return;
        };
        let updated = self.preview_edit_input.read(cx).value().to_string();
        match std::fs::write(ws.join(&safe), &updated) {
            Ok(()) => {
                self.preview_file_content = updated;
                self.preview_edit_mode = false;
                self.preview_save_notice = self.tr("已保存修改", "Saved file edits").into();
                if self.review_visible {
                    self.refresh_review(cx);
                }
            }
            Err(err) => self.preview_save_notice = format!("Save failed: {err}"),
        }
        cx.notify();
    }

    pub fn open_path_line_in_ide(&mut self, rel_path: String, line: usize, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let target = crate::open_external::preferred_ide_target();
        if let Err(err) =
            crate::open_external::open_file_at_line_in(target, &ws, &rel_path, line.max(1))
        {
            self.review_action_notice = err.to_string();
            cx.notify();
        }
    }

    pub fn open_preview_file_in_ide(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.selected_preview_file.clone() else {
            return;
        };
        let line = self.preview_line_start.unwrap_or(1);
        self.open_path_line_in_ide(rel, line, cx);
    }

    // ── Local Dev Server Preview & Verify ───────────────────────────────────

    pub fn start_dev_server_from_input(&mut self, cx: &mut Context<Self>) {
        let cmd = self.dev_server_cmd_input.read(cx).value().trim().to_string();
        let ws = self.active_workspace_dir();
        match self.dev_server.start(&ws, &cmd) {
            Ok(()) => {
                self.dev_server_notice = format!("Started: {cmd}");
                self.start_dev_server_poller(cx);
            }
            Err(err) => self.dev_server_notice = format!("Start failed: {err}"),
        }
        cx.notify();
    }

    pub fn stop_dev_server_action(&mut self, cx: &mut Context<Self>) {
        self.dev_server.stop();
        self.dev_server_poll_task = None;
        self.dev_server_notice = self.tr("开发服务器已停止", "Dev server stopped").into();
        cx.notify();
    }

    pub fn restart_dev_server_action(&mut self, cx: &mut Context<Self>) {
        let cmd = self.dev_server_cmd_input.read(cx).value().trim().to_string();
        let ws = self.active_workspace_dir();
        match self.dev_server.restart(&ws, &cmd) {
            Ok(()) => {
                self.dev_server_notice = format!("Restarted: {cmd}");
                self.start_dev_server_poller(cx);
            }
            Err(err) => self.dev_server_notice = format!("Restart failed: {err}"),
        }
        cx.notify();
    }

    pub fn start_dev_server_poller(&mut self, cx: &mut Context<Self>) {
        self.dev_server_poll_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep = this
                .update(cx, |this, cx| {
                    let snap = this.dev_server.snapshot();
                    let still_running = snap.running;
                    cx.notify();
                    still_running
                })
                .ok()
                .unwrap_or(false);
            if !keep {
                break;
            }
        }));
    }

    pub fn capture_preview_and_ask_agent(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let snap = self.dev_server.snapshot();
        let url = snap
            .detected_url
            .unwrap_or_else(|| "http://localhost:3000".into());
        let tail_logs = snap
            .logs
            .iter()
            .rev()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "Inspect the running local dev server at `{url}` using the `browser` tool (navigate, snapshot/screenshot, check console/network errors). Recent server logs:\n```text\n{tail_logs}\n```\n\nIdentify and fix any UI or runtime errors."
        );
        self.submit_prompt(prompt, cx);
    }

    // ── Git Stash & Commit History Actions ──────────────────────────────────

    pub fn stash_push_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_action_busy {
            return;
        }
        let msg = self.stash_msg_input.read(cx).value().trim().to_string();
        let ws = self.active_workspace_dir();
        self.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { crate::review::stash_push(&ws, &msg).await });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_action_busy = false;
                    match res {
                        Ok(Ok(out)) => {
                            this.stash_msg_input
                                .update(cx, |i, cx| i.clean(window, cx));
                            this.review_action_notice = if out.is_empty() {
                                this.tr("已创建 Stash", "Stashed changes").into()
                            } else {
                                out
                            };
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => this.review_action_notice = err.to_string(),
                        Err(err) => this.review_action_notice = err.to_string(),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn stash_pop_action(&mut self, reference: String, cx: &mut Context<Self>) {
        self.run_review_git_op(
            move |ws: std::path::PathBuf| async move {
                let _ = crate::review::stash_pop(&ws, &reference).await?;
                Ok(())
            },
            cx,
        );
    }

    pub fn stash_drop_action(&mut self, reference: String, cx: &mut Context<Self>) {
        self.run_review_git_op(
            move |ws: std::path::PathBuf| async move {
                let _ = crate::review::stash_drop(&ws, &reference).await?;
                Ok(())
            },
            cx,
        );
    }

    pub fn revert_commit_action(&mut self, hash: String, cx: &mut Context<Self>) {
        self.run_review_git_op(
            move |ws: std::path::PathBuf| async move {
                let _ = crate::review::revert_commit(&ws, &hash).await?;
                Ok(())
            },
            cx,
        );
    }

    pub fn cherry_pick_commit_action(&mut self, hash: String, cx: &mut Context<Self>) {
        self.run_review_git_op(
            move |ws: std::path::PathBuf| async move {
                let _ = crate::review::cherry_pick_commit(&ws, &hash).await?;
                Ok(())
            },
            cx,
        );
    }

    // ── Clone GitHub Repository into Sidebar ────────────────────────────────

    pub fn clone_github_repo_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clone_repo_busy {
            return;
        }
        let repo_input = self.clone_repo_input.read(cx).value().trim().to_string();
        if repo_input.is_empty() {
            return;
        }
        let dest_parent = self
            .workspace_dir
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.workspace_dir.clone());
        let proxy = self.preferences.proxy.clone();
        self.clone_repo_busy = true;
        self.clone_repo_notice = self
            .tr("正在克隆仓库（应用 Proxy/镜像）...", "Cloning repository (with proxy)...")
            .into();
        let worker = self.runtime.spawn_blocking(move || {
            crate::github::clone_github_repo_with_proxy(&repo_input, &dest_parent, &proxy)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.clone_repo_busy = false;
                    match res {
                        Ok(Ok(cloned_dir)) => {
                            this.clone_repo_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.clone_repo_notice =
                                format!("Cloned: {}", cloned_dir.display());
                            this.open_project_thread(cloned_dir, None, true, false, cx);
                        }
                        Ok(Err(err)) => this.clone_repo_notice = format!("Clone failed: {err}"),
                        Err(err) => this.clone_repo_notice = format!("Clone error: {err}"),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    // ── Direct SSH / Docker DevContainer Bridge ─────────────────────────────

    pub fn toggle_direct_remote_enabled(&mut self, cx: &mut Context<Self>) {
        self.preferences.direct_remote.enabled = !self.preferences.direct_remote.enabled;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_direct_remote_mode(&mut self, cx: &mut Context<Self>) {
        self.preferences.direct_remote.mode = match self.preferences.direct_remote.mode {
            pi_agent_core::DirectRemoteMode::Ssh => pi_agent_core::DirectRemoteMode::DockerExec,
            pi_agent_core::DirectRemoteMode::DockerExec => pi_agent_core::DirectRemoteMode::Ssh,
        };
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn save_direct_remote_settings(&mut self, cx: &mut Context<Self>) {
        self.preferences.direct_remote.target = self
            .direct_remote_target_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.preferences.direct_remote.remote_workdir = self
            .direct_remote_dir_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if let Ok(port) = self
            .direct_remote_port_input
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
        {
            self.preferences.direct_remote.ssh_port = port;
        }
        self.preferences.direct_remote.identity_file = self
            .direct_remote_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.schedule_save(cx);
        self.direct_remote_notice = self
            .tr("SSH / DevContainer 直连配置已保存", "Saved direct SSH / Container config")
            .into();
        cx.notify();
    }

    pub fn test_direct_remote_action(&mut self, cx: &mut Context<Self>) {
        self.save_direct_remote_settings(cx);
        if self.direct_remote_busy {
            return;
        }
        let cfg = self.preferences.direct_remote.clone();
        self.direct_remote_busy = true;
        self.direct_remote_notice = self
            .tr("正在测试 SSH / 容器连通性...", "Testing SSH / container connection...")
            .into();
        let worker = self
            .runtime
            .spawn(async move { pi_agent_core::ssh_bridge::test_direct_remote_connection(&cfg).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.direct_remote_busy = false;
                match res {
                    Ok(Ok(out)) => {
                        this.direct_remote_notice = format!("Connected: {out}");
                    }
                    Ok(Err(err)) => {
                        this.direct_remote_notice = format!("Connection failed: {err}");
                    }
                    Err(err) => this.direct_remote_notice = format!("Test error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Side-Chat (Ephemeral Thread) ─────────────────────────────────────────

    pub fn toggle_side_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side_chat_open = !self.side_chat_open;
        if self.side_chat_open {
            let input_focus = self.side_chat_input.read(cx).focus_handle(cx);
            input_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub fn clear_side_chat(&mut self, cx: &mut Context<Self>) {
        self.side_chat_task = None;
        self.side_chat_busy = false;
        self.side_chat_error = None;
        self.side_chat_messages.clear();
        cx.notify();
    }

    pub fn insert_side_chat_into_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self
            .side_chat_messages
            .iter()
            .rev()
            .find(|m| m.role == pi_agent_core::Role::Assistant && !m.content.trim().is_empty())
        else {
            return;
        };
        let snippet = format!("[Side-Chat Reference]\n{}", last.content.trim());
        self.input_state.update(cx, |input, cx| {
            let prev = input.value().to_string();
            let merged = if prev.trim().is_empty() {
                snippet
            } else {
                format!("{prev}\n\n{snippet}")
            };
            input.set_value(merged, window, cx);
        });
        cx.notify();
    }

    fn resolve_oneshot_model_config(
        &self,
        override_model: Option<&str>,
        temperature: f32,
    ) -> (pi_agent_core::ModelConfig, Vec<(String, String)>) {
        let creds = pi_agent_core::auth::CredentialStore::new(
            pi_agent_core::auth::CredentialStore::default_path(),
        );
        let env_fallback = (!self.api_key.trim().is_empty()).then_some(self.api_key.as_str());
        let preferred_model = self.effective_model_id();
        let target = override_model
            .filter(|m| !m.trim().is_empty())
            .and_then(|m| {
                self.provider_registry
                    .resolve_target(m.trim(), &creds, env_fallback)
            })
            .or_else(|| {
                self.provider_registry
                    .active_model()
                    .and_then(|active| {
                        self.provider_registry
                            .resolve_target(&active.key, &creds, env_fallback)
                    })
            })
            .or_else(|| {
                self.provider_registry
                    .resolve_target(&preferred_model, &creds, env_fallback)
            });

        match target {
            Some(resolved) => {
                let mut headers = Vec::new();
                if let Some(acct_hdr) = resolved.account_id_header {
                    headers.push(("chatgpt-account-id".to_string(), acct_hdr));
                }
                (
                    pi_agent_core::ModelConfig {
                        provider: resolved.wire_api.as_provider_tag().into(),
                        model: resolved.model_id,
                        api_base: Some(resolved.base_url),
                        api_key: resolved.bearer_token.or_else(|| {
                            (!self.api_key.trim().is_empty()).then(|| self.api_key.clone())
                        }),
                        temperature,
                        max_tokens: Some(4096),
                    },
                    headers,
                )
            }
            None => (
                pi_agent_core::ModelConfig {
                    provider: "openai-compatible".into(),
                    model: override_model
                        .filter(|m| !m.trim().is_empty())
                        .map(str::to_string)
                        .unwrap_or(preferred_model),
                    api_base: Some(self.api_base.clone()),
                    api_key: Some(self.api_key.clone()),
                    temperature,
                    max_tokens: Some(4096),
                },
                Vec::new(),
            ),
        }
    }

    pub fn send_side_chat_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_chat_busy {
            return;
        }
        let question = self.side_chat_input.read(cx).value().trim().to_string();
        if question.is_empty() {
            return;
        }
        self.side_chat_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.side_chat_error = None;
        self.side_chat_messages
            .push(pi_agent_core::Message::user(question));
        self.side_chat_busy = true;

        let (model, extra_headers) = self.resolve_oneshot_model_config(None, 0.2);

        let mut req_messages = Vec::with_capacity(self.side_chat_messages.len() + 1);
        req_messages.push(pi_agent_core::Message::system(format!(
            "You are a concise side-chat coding assistant helping in workspace `{}`. Answer directly without assuming tool execution.",
            self.active_workspace_dir().display()
        )));
        req_messages.extend(self.side_chat_messages.iter().cloned());

        let client = pi_agent_core::LlmClient::new().with_extra_headers(extra_headers);
        let worker = self.runtime.spawn(async move {
            let (tx, mut rx) = tokio::sync::mpsc::channel(128);
            let drain = tokio::spawn(async move {
                while rx.recv().await.is_some() {}
            });
            let res = client.stream_chat(&model, &req_messages, None, tx).await;
            let _ = drain.await;
            res
        });

        self.side_chat_task = Some(cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.side_chat_busy = false;
                this.side_chat_task = None;
                match res {
                    Ok(Ok(reply)) => this.side_chat_messages.push(reply),
                    Ok(Err(err)) => this.side_chat_error = Some(err.to_string()),
                    Err(err) => this.side_chat_error = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    // ── Terminal Saved Actions ───────────────────────────────────────────────

    pub fn save_terminal_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self
            .terminal_action_label_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let command = self
            .terminal_action_cmd_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if label.is_empty() || command.is_empty() {
            return;
        }
        let ws_key = self.active_workspace_dir().display().to_string();
        let entry = desktop_state::SavedTerminalAction {
            id: desktop_state::new_id(),
            label,
            command,
        };
        self.preferences
            .saved_terminal_actions
            .entry(ws_key)
            .or_default()
            .push(entry);
        self.terminal_action_label_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.terminal_action_cmd_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.terminal_action_editor_open = false;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn delete_terminal_action(&mut self, id: &str, cx: &mut Context<Self>) {
        let ws_key = self.active_workspace_dir().display().to_string();
        if let Some(list) = self.preferences.saved_terminal_actions.get_mut(&ws_key) {
            list.retain(|a| a.id != id);
            self.schedule_save(cx);
            cx.notify();
        }
    }

    pub fn run_saved_terminal_action(&mut self, command: String, cx: &mut Context<Self>) {
        self.terminal_visible = true;
        self.pty_manager.show_agent_logs = false;
        let cwd = self.active_workspace_dir();
        if let Ok(tab) = self.pty_manager.ensure_tab(&cwd) {
            let _ = tab.write_line(&command);
            self.start_pty_poller(cx);
        }
        cx.notify();
    }

    // ── Review Multi-File Overview & Fold All ────────────────────────────────

    pub fn toggle_review_all_files_mode(&mut self, cx: &mut Context<Self>) {
        self.review_all_files_mode = !self.review_all_files_mode;
        if self.review_all_files_mode {
            self.load_all_review_diffs(cx);
        }
        cx.notify();
    }

    pub fn load_all_review_diffs(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let mode = self.review.mode;
        let files: Vec<String> = self.review.files.iter().take(30).cloned().collect();
        if files.is_empty() || mode == review::ReviewMode::Untracked {
            return;
        }
        let worker = self.runtime.spawn(async move {
            let branch_base = if mode == review::ReviewMode::Branch {
                review::branch_diff_base(&ws).await
            } else {
                None
            };
            let mut out = HashMap::new();
            for path in files {
                let mut cmd = tokio::process::Command::new("git");
                cmd.arg("diff")
                    .arg("--no-ext-diff")
                    .arg("--no-textconv")
                    .arg("--no-color");
                if mode == review::ReviewMode::Staged {
                    cmd.arg("--cached");
                } else if mode == review::ReviewMode::Branch {
                    cmd.arg(branch_base.as_deref().unwrap_or("HEAD~1..HEAD"));
                }
                cmd.arg("--").arg(&path).current_dir(&ws);
                if let Ok(res) = cmd.output().await {
                    if res.status.success() {
                        let raw = String::from_utf8_lossy(&res.stdout);
                        out.insert(path, review::parse_unified_diff(&raw));
                    }
                }
            }
            out
        });
        cx.spawn(async move |this, cx| {
            if let Ok(map) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    this.review_all_diffs = map;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn expand_all_review_files(&mut self, cx: &mut Context<Self>) {
        self.review_collapsed_files.clear();
        cx.notify();
    }

    pub fn collapse_all_review_files(&mut self, cx: &mut Context<Self>) {
        for f in &self.review.files {
            self.review_collapsed_files.insert(f.clone());
        }
        cx.notify();
    }

    pub fn toggle_review_file_collapsed(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.review_collapsed_files.remove(path) {
            self.review_collapsed_files.insert(path.to_string());
        }
        cx.notify();
    }

    // ── Record Session -> SKILL.md ───────────────────────────────────────────

    pub fn save_session_as_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.skill_record_name_input.read(cx).value().trim().to_string();
        let desc = self.skill_record_desc_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.skill_record_notice = self.t().skills_notice_record_name_required.into();
            cx.notify();
            return;
        }
        let steps = pi_agent_core::extract_steps_from_session(&self.session);
        let recording = pi_agent_core::SkillRecording {
            name,
            description: desc,
            steps,
        };
        let ws = self.active_workspace_dir();
        match pi_agent_core::save_recorded_skill(&ws, &recording) {
            Ok(path) => {
                self.rebuild_skill_registry();
                self.skill_record_name_input
                    .update(cx, |i, cx| i.clean(window, cx));
                self.skill_record_desc_input
                    .update(cx, |i, cx| i.clean(window, cx));
                self.skill_record_open = false;
                self.skill_record_notice = format!("{}{}", self.t().skills_notice_saved_md_prefix, path.display());
            }
            Err(err) => {
                self.skill_record_notice = err.to_string();
            }
        }
        cx.notify();
    }

    // ── MCP Catalog & GitHub Community Registry ──────────────────────────────

    pub fn install_mcp_catalog_entry(
        &mut self,
        entry: pi_agent_core::mcp::McpCatalogEntry,
        cx: &mut Context<Self>,
    ) {
        self.mcp_registry_notice = format!(
            "{}: {}",
            self.tr("正在挂载 MCP", "Mounting MCP"),
            entry.config.name
        );
        self.mount_mcp_preset(entry.config, cx);
    }

    pub fn search_github_mcp_registry(&mut self, cx: &mut Context<Self>) {
        if self.mcp_registry_loading {
            return;
        }
        let query = self
            .mcp_registry_search_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let proxy = self.preferences.proxy.clone();
        self.mcp_registry_loading = true;
        self.mcp_registry_notice = self
            .tr("正在搜索 GitHub 开源 MCP 仓库…", "Searching GitHub MCP registry…")
            .into();
        let worker = self.runtime.spawn(async move {
            pi_agent_core::mcp::fetch_github_mcp_registry(&proxy, &query).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp_registry_loading = false;
                match res {
                    Ok(Ok(items)) => {
                        this.mcp_registry_notice = format!("Found {} repositories", items.len());
                        this.mcp_registry_results = items;
                    }
                    Ok(Err(err)) => {
                        this.mcp_registry_notice = format!("Search failed: {err}");
                    }
                    Err(err) => {
                        this.mcp_registry_notice = format!("Search error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Chrome Logged-In Session Bridge (CDP) ────────────────────────────────

    pub fn save_browser_cdp_url(&mut self, cx: &mut Context<Self>) {
        let url = self
            .browser_cdp_url_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.preferences.browser_cdp_url = url.clone();
        self.schedule_save(cx);
        self.browser_cdp_notice = if url.is_empty() {
            self.tr("已清除默认 CDP 地址（浏览器工具将自动启动新窗口）", "Cleared CDP URL (spawns standalone browser)")
                .into()
        } else {
            format!("Saved default Chrome CDP: {url}")
        };
        cx.notify();
    }

    pub fn test_chrome_cdp_bridge(&mut self, cx: &mut Context<Self>) {
        let url = self
            .browser_cdp_url_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let target = if url.is_empty() {
            "http://127.0.0.1:9222".to_string()
        } else {
            url
        };
        self.browser_cdp_notice = self.tr("正在探测 Chrome CDP…", "Probing Chrome CDP…").into();
        let worker = self
            .runtime
            .spawn(async move { pi_agent_core::probe_chrome_cdp(&target).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(probe)) => {
                        this.browser_cdp_notice = format!(
                            "Connected: {} ({} open tab(s))",
                            probe.browser_version,
                            probe.tabs.len()
                        );
                        this.browser_cdp_probe = Some(probe);
                    }
                    Ok(Err(err)) => {
                        this.browser_cdp_probe = None;
                        this.browser_cdp_notice = format!("CDP probe failed: {err}");
                    }
                    Err(err) => {
                        this.browser_cdp_notice = format!("CDP probe error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn launch_chrome_cdp_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match pi_agent_core::launch_chrome_with_debugging(9222) {
            Ok(msg) => {
                let endpoint = "http://127.0.0.1:9222".to_string();
                self.preferences.browser_cdp_url = endpoint.clone();
                self.browser_cdp_url_input
                    .update(cx, |i, cx| i.set_value(endpoint, window, cx));
                self.schedule_save(cx);
                self.browser_cdp_notice = msg;
            }
            Err(err) => {
                self.browser_cdp_notice = format!("Launch failed: {err}");
            }
        }
        cx.notify();
    }

    // ── GitHub PR AI Review, Review Submission & Issue Worktree ──────────────

    pub fn trigger_pr_ai_review(
        &mut self,
        pr: github::GhPrSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh_loading = true;
        self.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_pr_diff(&ws, pr.number, &proxy).map(|d| (pr, d)));
        cx.spawn_in(window, async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.gh_loading = false;
                match res {
                    Ok(Ok((pr, diff))) => {
                        this.new_conversation(window, cx);
                        this.session.title = format!("Review PR #{}", pr.number);
                        let prompt = github::format_pr_ai_review_prompt(&pr, &diff);
                        this.submit_prompt(prompt, cx);
                    }
                    Ok(Err(err)) => this.gh_error = err.to_string(),
                    Err(err) => this.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn submit_pr_review_action(
        &mut self,
        pr_number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let body = self.gh_review_body_input.read(cx).value().trim().to_string();
        let event = self.gh_review_event;
        let comments: Vec<github::DraftPrReviewComment> = self
            .review
            .comments
            .iter()
            .map(|c| github::DraftPrReviewComment {
                path: c.file_path.clone(),
                line: c.line_number.max(1),
                body: c.body.clone(),
            })
            .collect();
        if body.is_empty() && comments.is_empty() {
            self.gh_error = self
                .tr("请填写 Review 总结或先添加行内评论", "Enter a review summary or add inline comments first")
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh_loading = true;
        self.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            github::submit_pr_review(&ws, pr_number, event, &body, &comments, &proxy)
        });
        self.gh_review_body_input
            .update(cx, |i, cx| i.clean(window, cx));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review.comments.clear();
                        this.review_action_notice = format!("Submitted {} review to PR #{pr_number}", event.label());
                        this.load_pr_comments_panel(pr_number, cx);
                    }
                    Ok(Err(err)) => this.gh_error = err.to_string(),
                    Err(err) => this.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn start_issue_worktree_task(
        &mut self,
        issue: github::GhIssueSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        if !pi_agent_core::worktree::is_git_repo(&ws) {
            self.start_thread_from_issue(issue, window, cx);
            return;
        }
        let new_id = format!("issue-{}-{}", issue.number, &desktop_state::new_id()[..6]);
        let thread_id = new_id.clone();
        let worker = self
            .runtime
            .spawn_blocking(move || pi_agent_core::worktree::create_thread_worktree(&ws, &new_id));
        cx.spawn_in(window, async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(Ok(info)) => {
                        let mut session = Session::new(
                            thread_id.clone(),
                            format!("#{} {}", issue.number, issue.title),
                        );
                        session.set_engine(this.preferences.engine);
                        session.worktree_path = Some(info.path.display().to_string());
                        session.worktree_branch = Some(info.branch);
                        session.base_branch = Some(info.base_branch);
                        this.session_linked_issues
                            .insert(thread_id.clone(), issue.number);
                        this.session_summaries.insert(
                            thread_id.clone(),
                            desktop_state::SessionSummary::from_session(&session),
                        );
                        this.session_history.insert(thread_id.clone(), session);
                        this.conversations.insert(
                            0,
                            ConversationItem {
                                id: thread_id.clone(),
                                title: format!("#{} {}", issue.number, issue.title),
                                is_active: false,
                            },
                        );
                        this.switch_to_session(&thread_id, window, cx);
                        this.submit_prompt(github::format_issue_task_prompt(&issue), cx);
                        this.refresh_worktrees_panel(cx);
                    }
                    _ => this.start_thread_from_issue(issue, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Composer Prompt History & Undo ───────────────────────────────────────

    pub fn recall_prompt_history_prev(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let len = self.preferences.prompt_history.len();
        if len == 0 {
            return false;
        }
        let next_idx = match self.prompt_history_cursor {
            None => {
                self.prompt_history_stashed_draft = self.input_state.read(cx).value().to_string();
                len - 1
            }
            Some(0) => 0,
            Some(cur) => cur - 1,
        };
        let entry = self.preferences.prompt_history[next_idx].clone();
        self.prompt_history_cursor = Some(next_idx);
        self.input_state
            .update(cx, |i, cx| i.set_value(entry, window, cx));
        cx.notify();
        true
    }

    pub fn recall_prompt_history_next(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(cur) = self.prompt_history_cursor else {
            return false;
        };
        let len = self.preferences.prompt_history.len();
        if cur + 1 < len {
            let next_idx = cur + 1;
            let entry = self.preferences.prompt_history[next_idx].clone();
            self.prompt_history_cursor = Some(next_idx);
            self.input_state
                .update(cx, |i, cx| i.set_value(entry, window, cx));
        } else {
            self.prompt_history_cursor = None;
            let draft = std::mem::take(&mut self.prompt_history_stashed_draft);
            self.input_state
                .update(cx, |i, cx| i.set_value(draft, window, cx));
        }
        cx.notify();
        true
    }

    pub fn undo_composer_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(prev) = self.composer_undo_stack.pop() {
            self.input_state
                .update(cx, |i, cx| i.set_value(prev, window, cx));
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn refresh_codex_ecosystem(&mut self, cx: &mut Context<Self>) {
        if self.codex_ecosystem_refreshing {
            return;
        }
        self.codex_ecosystem_refreshing = true;
        let ws = self.active_workspace_dir();
        let auto_sync = self.preferences.codex_auto_sync_enabled;
        let rules_enabled = self.preferences.codex_rules_enabled;
        let memories_enabled = self.preferences.codex_memories_enabled;
        let managed_shell_env = self.preferences.managed_shell_env_policy.clone();
        let managed_catalog = self.preferences.managed_model_catalog.clone();
        let plugin_overrides = self.preferences.codex_plugin_overrides.clone();
        let skill_i18n_cache = self.skill_i18n_cache.clone();

        let worker = cx.background_executor().spawn(async move {
            let managed_plugins_dir = pi_agent_core::default_managed_plugins_dir();
            let codex_home = pi_agent_core::codex_config::default_codex_dir();
            let managed_memories_dir = pi_agent_core::default_managed_codex_memories_dir();
            let has_external_codex_dir = codex_home.as_deref().is_some_and(|p| p.is_dir());
            let codex_plugins = Some(pi_agent_core::discover_managed_and_external_codex_plugins(
                managed_plugins_dir.as_deref(),
                codex_home.as_deref(),
                auto_sync,
            ));
            let codex_approval_rules = if rules_enabled && auto_sync {
                pi_agent_core::load_default_codex_approval_rules()
            } else {
                Vec::new()
            };
            let home = pi_agent_core::workspace_context::user_home_dir();
            let custom_prompts =
                pi_agent_core::custom_prompts::discover_custom_prompts(&ws, home.as_deref());
            let (codex_shell_env_policy, codex_shell_env_from_managed) =
                if let Some(ref managed_policy) = managed_shell_env {
                    if !managed_policy.is_default() {
                        (managed_policy.clone(), true)
                    } else if auto_sync {
                        (pi_agent_core::load_default_shell_environment_policy(), false)
                    } else {
                        (pi_agent_core::CodexShellEnvPolicy::default(), false)
                    }
                } else if auto_sync {
                    (pi_agent_core::load_default_shell_environment_policy(), false)
                } else {
                    (pi_agent_core::CodexShellEnvPolicy::default(), false)
                };
            let (codex_model_catalog, codex_model_catalog_from_managed) =
                if !managed_catalog.is_empty() {
                    (managed_catalog, true)
                } else if auto_sync {
                    (pi_agent_core::load_default_model_catalog(), false)
                } else {
                    (Vec::new(), false)
                };
            let codex_memory_overview = if memories_enabled {
                pi_agent_core::inspect_effective_codex_memories(
                    managed_memories_dir.as_deref(),
                    codex_home.as_deref(),
                    auto_sync,
                )
            } else {
                None
            };
            let active_plugin_skills = codex_plugins
                .as_ref()
                .map(|s| s.active_skills(&plugin_overrides))
                .unwrap_or_default();
            let mut skill_registry =
                SkillRegistry::with_workspace_and_plugin_skills(&ws, active_plugin_skills);
            skill_i18n_cache.apply_to_registry(&mut skill_registry);
            let discovered_mcp = if auto_sync {
                Some(
                    pi_agent_core::mcp::discover_all_mcp_servers(&ws, codex_home.as_deref())
                        .servers,
                )
            } else {
                None
            };
            (
                has_external_codex_dir,
                codex_plugins,
                codex_approval_rules,
                custom_prompts,
                codex_shell_env_policy,
                codex_shell_env_from_managed,
                codex_model_catalog,
                codex_model_catalog_from_managed,
                codex_memory_overview,
                skill_registry,
                discovered_mcp,
            )
        });
        cx.spawn(async move |this, cx| {
            let (
                has_external_codex_dir,
                codex_plugins,
                codex_approval_rules,
                custom_prompts,
                codex_shell_env_policy,
                codex_shell_env_from_managed,
                codex_model_catalog,
                codex_model_catalog_from_managed,
                codex_memory_overview,
                skill_registry,
                discovered_mcp,
            ) = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.codex_ecosystem_refreshing = false;
                this.has_external_codex_dir = has_external_codex_dir;
                this.codex_plugins = codex_plugins;
                this.codex_approval_rules = codex_approval_rules;
                this.custom_prompts = custom_prompts;
                this.codex_shell_env_policy = codex_shell_env_policy;
                this.codex_shell_env_from_managed = codex_shell_env_from_managed;
                let context_overrides: Vec<(String, usize)> = codex_model_catalog
                    .iter()
                    .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
                    .collect();
                if !context_overrides.is_empty() {
                    pi_agent_core::compact::register_model_context_windows(&context_overrides);
                }
                this.codex_model_catalog = codex_model_catalog;
                this.codex_model_catalog_from_managed = codex_model_catalog_from_managed;
                this.codex_memory_overview = codex_memory_overview;
                this.skill_registry = skill_registry;

                let mut synced_mcp = 0usize;
                if let Some(servers) = discovered_mcp {
                    for srv in servers {
                        if !this
                            .preferences
                            .mcp_servers
                            .iter()
                            .any(|e| e.id == srv.id || e.name == srv.name)
                        {
                            if srv.enabled {
                                let mgr = this.mcp_manager.clone();
                                let srv_conn = srv.clone();
                                this.runtime.spawn(async move {
                                    let _ = mgr.connect_server(srv_conn).await;
                                });
                            }
                            this.preferences.mcp_servers.push(srv);
                            synced_mcp += 1;
                        }
                    }
                }
                if let Some(ref snap) = this.codex_plugins {
                    for srv in snap.active_mcp_servers(&this.preferences.codex_plugin_overrides) {
                        let is_managed_plugin_srv = srv
                            .source
                            .as_deref()
                            .and_then(|s| s.strip_prefix("codex_plugin:"))
                            .is_some_and(|pid| {
                                snap.plugins.iter().any(|p| {
                                    p.id == pid
                                        && p.source
                                            == pi_agent_core::CodexPluginSource::ManagedLocal
                                })
                            });
                        if let Some(existing) = this
                            .preferences
                            .mcp_servers
                            .iter_mut()
                            .find(|e| e.id == srv.id || e.name == srv.name)
                        {
                            if is_managed_plugin_srv && existing.source == srv.source {
                                existing.command = srv.command;
                                existing.args = srv.args;
                                existing.cwd = srv.cwd;
                                existing.env = srv.env;
                            }
                        } else if is_managed_plugin_srv || this.preferences.codex_auto_sync_enabled
                        {
                            if srv.enabled {
                                let mgr = this.mcp_manager.clone();
                                let srv_conn = srv.clone();
                                this.runtime.spawn(async move {
                                    let _ = mgr.connect_server(srv_conn).await;
                                });
                            }
                            this.preferences.mcp_servers.push(srv);
                            synced_mcp += 1;
                        }
                    }
                }
                let plugin_count = this.codex_plugins.as_ref().map(|s| s.plugins.len()).unwrap_or(0);
                let rules_count = this.codex_approval_rules.len();
                this.codex_plugin_notice = if this.language == Language::Chinese {
                    format!("已刷新 Codex 生态：{plugin_count} 个插件，{rules_count} 条外部规则，新增 {synced_mcp} 个 MCP")
                } else {
                    format!("Refreshed Codex ecosystem: {plugin_count} plugin(s), {rules_count} external rule(s), {synced_mcp} new MCP")
                };
                this.persist_active_session();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_codex_auto_sync(&mut self, cx: &mut Context<Self>) {
        self.preferences.codex_auto_sync_enabled = !self.preferences.codex_auto_sync_enabled;
        self.refresh_codex_ecosystem(cx);
    }

    pub fn toggle_codex_rules(&mut self, cx: &mut Context<Self>) {
        self.preferences.codex_rules_enabled = !self.preferences.codex_rules_enabled;
        self.codex_approval_rules =
            if self.preferences.codex_rules_enabled && self.preferences.codex_auto_sync_enabled {
                pi_agent_core::load_default_codex_approval_rules()
            } else {
                Vec::new()
            };
        self.persist_active_session();
        cx.notify();
    }

    pub fn toggle_codex_memories(&mut self, cx: &mut Context<Self>) {
        self.preferences.codex_memories_enabled = !self.preferences.codex_memories_enabled;
        let managed_memories_dir = pi_agent_core::default_managed_codex_memories_dir();
        let codex_home = pi_agent_core::codex_config::default_codex_dir();
        self.codex_memory_overview = if self.preferences.codex_memories_enabled {
            pi_agent_core::inspect_effective_codex_memories(
                managed_memories_dir.as_deref(),
                codex_home.as_deref(),
                self.preferences.codex_auto_sync_enabled,
            )
        } else {
            None
        };
        self.persist_active_session();
        cx.notify();
    }

    fn import_codex_automations_from(&mut self, codex_home: &std::path::Path) -> usize {
        let discovered = pi_agent_core::discover_codex_automations(codex_home);
        let now = desktop_state::now();
        let mut added = 0usize;
        for job in discovered {
            let import_id = format!("codex-auto-{}", job.id);
            if self
                .automations
                .iter()
                .any(|existing| existing.id == import_id || existing.name == job.name)
            {
                continue;
            }
            let schedule_kind = match job.schedule_kind.as_str() {
                "daily" => desktop_state::AutomationScheduleKind::Daily,
                "weekly" => desktop_state::AutomationScheduleKind::Weekly,
                "cron" => desktop_state::AutomationScheduleKind::Cron,
                _ => desktop_state::AutomationScheduleKind::Interval,
            };
            let mut full_prompt = job.prompt.clone();
            if !job.cwds.is_empty() {
                full_prompt = format!(
                    "[Target workspaces: {}]\n\n{}",
                    job.cwds.join(", "),
                    full_prompt
                );
            }
            if let Some(mem) = job.memory_markdown.as_deref().filter(|m| !m.is_empty()) {
                full_prompt.push_str(&format!("\n\n[Imported Codex Automation Memory]:\n{mem}"));
            }
            self.automations.push(desktop_state::Automation {
                id: import_id,
                name: job.name,
                prompt: full_prompt,
                minutes: job.interval_minutes.max(1),
                enabled: job.enabled,
                next_run: now + u64::from(job.interval_minutes.max(1)) * 60,
                schedule_kind,
                cron_expr: job.cron_expr,
                use_worktree: true,
                last_run_at: None,
                last_status: Some(format!("Imported from Codex ({})", job.status)),
                ..Default::default()
            });
            added += 1;
        }
        added
    }

    pub fn import_codex_automations(&mut self, cx: &mut Context<Self>) {
        let Some(codex_home) = pi_agent_core::codex_config::default_codex_dir() else {
            let msg = self
                .tr(
                    "~/.codex/automations 中未发现可导入的自动化任务",
                    "No automations found in ~/.codex/automations",
                )
                .to_string();
            self.automation_gh_notice = msg.clone();
            self.codex_plugin_notice = msg;
            cx.notify();
            return;
        };
        let discovered = pi_agent_core::discover_codex_automations(&codex_home);
        if discovered.is_empty() {
            let msg = self
                .tr(
                    "~/.codex/automations 中未发现可导入的自动化任务",
                    "No automations found in ~/.codex/automations",
                )
                .to_string();
            self.automation_gh_notice = msg.clone();
            self.codex_plugin_notice = msg;
            cx.notify();
            return;
        }
        let added = self.import_codex_automations_from(&codex_home);
        let notice = if self.language == Language::Chinese {
            format!("已从 ~/.codex/automations 导入 {added} 个自动化任务")
        } else {
            format!("Imported {added} automation(s) from ~/.codex/automations")
        };
        self.automation_gh_notice = notice.clone();
        self.codex_plugin_notice = notice;
        self.persist_active_session();
        cx.notify();
    }

    pub fn migrate_codex_ecosystem_from(
        &mut self,
        codex_home: PathBuf,
        cx: &mut Context<Self>,
    ) -> String {
        if !codex_home.is_dir() {
            return String::new();
        }
        let mut plugins_migrated = 0usize;
        if let Some(managed_plugins_dir) = pi_agent_core::default_managed_plugins_dir() {
            if let Ok(rep) =
                pi_agent_core::migrate_codex_plugins_to_managed(&codex_home, &managed_plugins_dir, None)
            {
                plugins_migrated = rep.migrated_plugins;
            }
        }

        let imported_rules = pi_agent_core::import_codex_approval_rules(&codex_home);
        let rules_added =
            pi_agent_core::merge_codex_approval_rules(&mut self.approval_rules, imported_rules);

        let mut mem_copied = false;
        if let Some(managed_memories_dir) = pi_agent_core::default_managed_codex_memories_dir() {
            if let Ok(rep) =
                pi_agent_core::snapshot_codex_memories_to_managed(&codex_home, &managed_memories_dir)
            {
                if rep.copied_markdown_files > 0 || rep.copied_sqlite_dbs > 0 {
                    mem_copied = true;
                }
                if let Some(summary_text) = rep.summary_excerpt {
                    let item = pi_agent_core::MemoryItem {
                        id: "codex-imported-summary".into(),
                        scope: pi_agent_core::MemoryScope::Global,
                        workspace_key: None,
                        title: "Imported Codex Memory Summary".into(),
                        content: summary_text,
                        pinned: false,
                        updated_at: desktop_state::now(),
                    };
                    if let Some(existing) = self
                        .local_memories
                        .iter_mut()
                        .find(|m| m.id == "codex-imported-summary")
                    {
                        *existing = item;
                    } else {
                        self.local_memories.push(item);
                    }
                    let _ = pi_agent_core::save_memories(
                        &pi_agent_core::default_memory_store_path(),
                        &self.local_memories,
                    );
                }
            }
        }

        let home = pi_agent_core::workspace_context::user_home_dir();
        let skills_copied = pi_agent_core::skills::default_managed_user_skills_dir(home.as_deref())
            .and_then(|dst| {
                pi_agent_core::skills::migrate_codex_skills_to_managed(&codex_home, &dst).ok()
            })
            .unwrap_or(0);
        let prompts_copied =
            pi_agent_core::custom_prompts::default_user_prompts_dir(home.as_deref())
                .and_then(|dst| {
                    pi_agent_core::custom_prompts::migrate_codex_prompts_to_managed(
                        &codex_home,
                        &dst,
                    )
                    .ok()
                })
                .unwrap_or(0);

        let shell_env = pi_agent_core::load_shell_environment_policy(&codex_home);
        if !shell_env.is_default() {
            self.preferences.managed_shell_env_policy = Some(shell_env);
        }
        let catalog = pi_agent_core::load_model_catalog(&codex_home);
        if !catalog.is_empty() {
            self.preferences.managed_model_catalog = catalog;
        }
        let autos_added = self.import_codex_automations_from(&codex_home);

        self.refresh_codex_ecosystem(cx);
        let msg = if self.language == Language::Chinese {
            format!(
                "已托管到本地：{plugins_migrated} 个插件 · {rules_added} 条 Rules · {skills_copied} 个 Skills · {prompts_copied} 个 Prompts · {autos_added} 个自动化{}（可安全卸载 Codex Desktop）",
                if mem_copied { " · 记忆快照" } else { "" }
            )
        } else {
            format!(
                "Migrated locally: {plugins_migrated} plugin(s), {rules_added} rule(s), {skills_copied} skill(s), {prompts_copied} prompt(s), {autos_added} automation(s){} (safe to uninstall Codex Desktop)",
                if mem_copied { ", memory snapshot" } else { "" }
            )
        };
        self.codex_plugin_notice = msg.clone();
        self.persist_active_session();
        cx.notify();
        msg
    }

    pub fn migrate_all_codex_ecosystem_to_local(&mut self, cx: &mut Context<Self>) {
        let Some(codex_home) = pi_agent_core::codex_config::default_codex_dir()
            .filter(|p| p.is_dir())
        else {
            self.codex_plugin_notice = self
                .tr(
                    "未检测到本机 ~/.codex 目录，当前已全部使用本地托管存储",
                    "No local ~/.codex directory found; already running fully self-managed",
                )
                .into();
            cx.notify();
            return;
        };
        self.migrate_codex_ecosystem_from(codex_home, cx);
    }

    pub fn migrate_single_codex_plugin_to_local(
        &mut self,
        plugin_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(codex_home) = pi_agent_core::codex_config::default_codex_dir() else {
            self.codex_plugin_notice = self.tr("未找到 ~/.codex 目录", "~/.codex not found").into();
            cx.notify();
            return;
        };
        let Some(managed_plugins_dir) = pi_agent_core::default_managed_plugins_dir() else {
            return;
        };
        let ids = [plugin_id.to_string()];
        match pi_agent_core::migrate_codex_plugins_to_managed(
            &codex_home,
            &managed_plugins_dir,
            Some(&ids),
        ) {
            Ok(rep) => {
                self.refresh_codex_ecosystem(cx);
                self.codex_plugin_notice = if self.language == Language::Chinese {
                    format!(
                        "已将插件 {} 复制到本地托管目录（{} 个插件）",
                        plugin_id, rep.migrated_plugins
                    )
                } else {
                    format!(
                        "Copied plugin {} to local managed storage ({} plugin)",
                        plugin_id, rep.migrated_plugins
                    )
                };
            }
            Err(err) => {
                self.codex_plugin_notice = format!("Migration failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub fn toggle_codex_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let Some(snap) = self.codex_plugins.clone() else {
            return;
        };
        let Some(plugin) = snap.plugins.iter().find(|p| p.id == plugin_id).cloned() else {
            return;
        };
        if matches!(
            plugin.compatibility,
            pi_agent_core::CodexPluginCompatibility::HostPrivateReplaced { .. }
        ) {
            self.codex_plugin_notice = self
                .tr(
                    "该插件依赖 ChatGPT 私有宿主，已由原生能力自动替代",
                    "This plugin relies on private ChatGPT host pipes and is replaced by native capabilities",
                )
                .into();
            cx.notify();
            return;
        }
        let currently_enabled =
            snap.is_plugin_effectively_enabled(&plugin, &self.preferences.codex_plugin_overrides);
        let next_enabled = !currently_enabled;
        self.preferences
            .codex_plugin_overrides
            .insert(plugin_id.to_string(), next_enabled);
        if plugin.source == pi_agent_core::CodexPluginSource::ManagedLocal {
            if let Some(managed_dir) = pi_agent_core::default_managed_plugins_dir() {
                let _ = pi_agent_core::set_managed_plugin_enabled(
                    &managed_dir,
                    plugin_id,
                    next_enabled,
                );
            }
        }

        if next_enabled {
            for srv in &plugin.mcp_servers {
                if let Some(existing) = self
                    .preferences
                    .mcp_servers
                    .iter_mut()
                    .find(|e| e.id == srv.id || e.name == srv.name)
                {
                    existing.enabled = srv.enabled;
                } else {
                    self.preferences.mcp_servers.push(srv.clone());
                }
                if srv.enabled {
                    let mgr = self.mcp_manager.clone();
                    let cfg = srv.clone();
                    self.runtime.spawn(async move {
                        let _ = mgr.connect_server(cfg).await;
                    });
                }
            }
        } else {
            for srv in &plugin.mcp_servers {
                self.mcp_manager.disconnect_server(&srv.id);
                if let Some(existing) = self
                    .preferences
                    .mcp_servers
                    .iter_mut()
                    .find(|e| e.id == srv.id)
                {
                    existing.enabled = false;
                }
            }
        }

        self.rebuild_skill_registry();
        self.persist_active_session();
        cx.notify();
    }

    pub fn sync_codex_marketplace(&mut self, mp_name: &str, cx: &mut Context<Self>) {
        let Some(snap) = &self.codex_plugins else {
            return;
        };
        let Some(mp) = snap
            .marketplaces
            .iter()
            .find(|m| m.name == mp_name)
            .cloned()
        else {
            return;
        };
        let Some(managed_plugins_dir) = pi_agent_core::default_managed_plugins_dir() else {
            return;
        };
        let proxy = self.preferences.proxy.clone();
        self.codex_plugin_busy = true;
        self.codex_plugin_notice = if self.language == Language::Chinese {
            format!("正在同步插件源 {}...", mp.name)
        } else {
            format!("Syncing marketplace {}...", mp.name)
        };
        cx.notify();

        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::sync_git_marketplace_to_managed(&managed_plugins_dir, &mp, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.codex_plugin_busy = false;
                match res {
                    Ok(Ok(outcome)) => {
                        this.refresh_codex_ecosystem(cx);
                        this.codex_plugin_notice = if this.language == Language::Chinese {
                            format!(
                                "已同步插件源 {}：更新 {} 个插件",
                                outcome.marketplace_name,
                                outcome.installed_plugins.len()
                            )
                        } else {
                            format!(
                                "Synced marketplace {}: {} plugin(s)",
                                outcome.marketplace_name,
                                outcome.installed_plugins.len()
                            )
                        };
                    }
                    Ok(Err(err)) => {
                        this.codex_plugin_notice = format!("Sync failed: {err:#}");
                    }
                    Err(err) => {
                        this.codex_plugin_notice = format!("Sync task failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn install_codex_marketplace_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = self.codex_marketplace_url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            return;
        }
        let Some(managed_plugins_dir) = pi_agent_core::default_managed_plugins_dir() else {
            self.codex_plugin_notice = self
                .tr("无法定位本地托管插件目录", "Could not locate managed plugins directory")
                .into();
            cx.notify();
            return;
        };
        let proxy = self.preferences.proxy.clone();
        self.codex_plugin_busy = true;
        self.codex_plugin_notice = self
            .tr("正在克隆安装插件源到本地托管目录...", "Cloning marketplace to local managed storage...")
            .into();
        cx.notify();

        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::install_marketplace_from_url_to_managed(
                &managed_plugins_dir,
                None,
                &url,
                None,
                &proxy,
            )
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.codex_plugin_busy = false;
                    match res {
                        Ok(Ok(outcome)) => {
                            this.codex_marketplace_url_input
                                .update(cx, |i, cx| i.clean(window, cx));
                            this.refresh_codex_ecosystem(cx);
                            this.codex_plugin_notice = if this.language == Language::Chinese {
                                format!(
                                    "已安装插件源 {}（{} 个插件）",
                                    outcome.marketplace_name,
                                    outcome.installed_plugins.len()
                                )
                            } else {
                                format!(
                                    "Installed marketplace {} ({} plugin(s))",
                                    outcome.marketplace_name,
                                    outcome.installed_plugins.len()
                                )
                            };
                        }
                        Ok(Err(err)) => {
                            this.codex_plugin_notice = format!("Install failed: {err:#}");
                        }
                        Err(err) => {
                            this.codex_plugin_notice = format!("Install task failed: {err}");
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn start_mcp_oauth_login(&mut self, server_id: &str, cx: &mut Context<Self>) {
        let Some(cfg) = self
            .preferences
            .mcp_servers
            .iter()
            .find(|s| s.id == server_id)
            .cloned()
        else {
            return;
        };
        let oauth_cfg = cfg.oauth.clone().unwrap_or_default();
        let sid = cfg.id.clone();
        let url = cfg.url.clone();
        self.mcp_notice = if self.language == Language::Chinese {
            format!("正在为 {} 启动 OAuth 登录...", cfg.name)
        } else {
            format!("Starting OAuth login for {}...", cfg.name)
        };
        cx.notify();

        let worker = self.runtime.spawn(async move {
            let (auth_url, flow) =
                pi_agent_core::mcp::oauth::begin_mcp_oauth(&sid, &url, &oauth_cfg).await?;
            let _ = crate::execution::open_external_url(auth_url.as_str());
            let token = pi_agent_core::mcp::oauth::wait_for_callback_and_exchange(flow).await?;
            pi_agent_core::mcp::oauth::save_mcp_oauth_token(&sid, &token)?;
            Ok::<_, anyhow::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.mcp_notice = if this.language == Language::Chinese {
                            format!("{} OAuth 登录成功，正在重连...", cfg.name)
                        } else {
                            format!("{} OAuth login succeeded, reconnecting...", cfg.name)
                        };
                        this.mount_mcp_preset(cfg.clone(), cx);
                    }
                    Ok(Err(err)) => {
                        this.mcp_notice = format!("OAuth failed: {err:#}");
                    }
                    Err(err) => {
                        this.mcp_notice = format!("OAuth task failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_use_local_memories(&mut self, cx: &mut Context<Self>) {
        self.preferences.use_local_memories = !self.preferences.use_local_memories;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn toggle_generate_local_memories(&mut self, cx: &mut Context<Self>) {
        self.preferences.generate_local_memories = !self.preferences.generate_local_memories;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn toggle_memory_scope_workspace(&mut self, cx: &mut Context<Self>) {
        self.memory_scope_workspace = !self.memory_scope_workspace;
        cx.notify();
    }

    pub(crate) fn add_local_memory_from_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self.memory_title_input.read(cx).value().trim().to_string();
        let content = self.memory_content_input.read(cx).value().trim().to_string();
        if title.is_empty() || content.is_empty() {
            self.memory_notice = self
                .tr("请填写标题和记忆内容", "Enter both title and content")
                .into();
            cx.notify();
            return;
        }
        let now = desktop_state::now();
        let (scope, workspace_key) = if self.memory_scope_workspace {
            (
                pi_agent_core::MemoryScope::Workspace,
                Some(self.active_workspace_dir().to_string_lossy().to_string()),
            )
        } else {
            (pi_agent_core::MemoryScope::Global, None)
        };
        let item = pi_agent_core::MemoryItem {
            id: format!("mem-{now}"),
            scope,
            workspace_key,
            title,
            content,
            pinned: false,
            updated_at: now,
        };
        pi_agent_core::merge_memories(&mut self.local_memories, vec![item]);
        let _ = pi_agent_core::save_memories(
            &pi_agent_core::default_memory_store_path(),
            &self.local_memories,
        );
        self.memory_title_input.update(cx, |i, cx| i.clean(window, cx));
        self.memory_content_input.update(cx, |i, cx| i.clean(window, cx));
        self.memory_notice = self.tr("已保存本地记忆", "Local memory saved").into();
        cx.notify();
    }

    pub(crate) fn delete_local_memory(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.local_memories.len();
        self.local_memories.retain(|m| m.id != id);
        if self.memory_editing_id.as_deref() == Some(id) {
            self.memory_editing_id = None;
        }
        if self.local_memories.len() != before {
            let _ = pi_agent_core::save_memories(
                &pi_agent_core::default_memory_store_path(),
                &self.local_memories,
            );
            self.memory_notice = self.tr("已删除记忆", "Memory deleted").into();
            cx.notify();
        }
    }

    pub(crate) fn toggle_local_memory_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(pinned) = pi_agent_core::local_memory::toggle_memory_pin(&mut self.local_memories, id) {
            let _ = pi_agent_core::save_memories(
                &pi_agent_core::default_memory_store_path(),
                &self.local_memories,
            );
            self.memory_notice = if pinned {
                self.tr("📌 已置顶记忆（优先注入提示词）", "📌 Memory pinned (priority injection)").into()
            } else {
                self.tr("已取消置顶", "Unpinned memory").into()
            };
            cx.notify();
        }
    }

    pub(crate) fn toggle_local_memory_scope(&mut self, id: &str, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir().to_string_lossy().to_string();
        if let Some(scope) = pi_agent_core::local_memory::toggle_memory_scope(
            &mut self.local_memories,
            id,
            &ws,
        ) {
            let _ = pi_agent_core::save_memories(
                &pi_agent_core::default_memory_store_path(),
                &self.local_memories,
            );
            self.memory_notice = match scope {
                pi_agent_core::MemoryScope::Global => {
                    self.tr("已切换为全局记忆", "Moved memory to Global scope").into()
                }
                pi_agent_core::MemoryScope::Workspace => {
                    self.tr("已切换为工作区记忆", "Moved memory to Workspace scope").into()
                }
            };
            cx.notify();
        }
    }

    pub(crate) fn start_edit_local_memory(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.local_memories.iter().find(|m| m.id == id).cloned() else {
            return;
        };
        self.memory_editing_id = Some(item.id);
        self.memory_edit_title_input
            .update(cx, |i, cx| i.set_value(item.title, window, cx));
        self.memory_edit_content_input
            .update(cx, |i, cx| i.set_value(item.content, window, cx));
        cx.notify();
    }

    pub(crate) fn save_edit_local_memory(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.memory_editing_id.clone() else {
            return;
        };
        let title = self.memory_edit_title_input.read(cx).value().to_string();
        let content = self.memory_edit_content_input.read(cx).value().to_string();
        if pi_agent_core::local_memory::update_memory_item(
            &mut self.local_memories,
            &id,
            &title,
            &content,
        ) {
            let _ = pi_agent_core::save_memories(
                &pi_agent_core::default_memory_store_path(),
                &self.local_memories,
            );
            self.memory_editing_id = None;
            self.memory_notice = self.tr("已更新记忆内容", "Updated memory item").into();
        }
        cx.notify();
    }

    pub(crate) fn cancel_edit_local_memory(&mut self, cx: &mut Context<Self>) {
        self.memory_editing_id = None;
        cx.notify();
    }

    pub(crate) fn distill_active_session_memories(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir().to_string_lossy().to_string();
        let incoming = pi_agent_core::distill_session_memories(&self.session, &ws);
        let added = pi_agent_core::merge_memories(&mut self.local_memories, incoming);
        if added > 0 {
            let _ = pi_agent_core::save_memories(
                &pi_agent_core::default_memory_store_path(),
                &self.local_memories,
            );
        }
        self.memory_notice = if self.language == Language::Chinese {
            format!("已从当前会话提炼 {added} 条记忆")
        } else {
            format!("Distilled {added} memory item(s) from active session")
        };
        cx.notify();
    }

    pub(crate) fn export_workspace_memory_md_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        match pi_agent_core::export_workspace_memory_md(&ws, &self.local_memories) {
            Ok(path) => {
                self.memory_notice = format!("Exported {}", path.display());
            }
            Err(err) => {
                self.memory_notice = format!("Export failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub(crate) fn set_personality(
        &mut self,
        personality: pi_agent_core::AgentPersonality,
        cx: &mut Context<Self>,
    ) {
        self.preferences.personality = personality;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn save_personality_note(&mut self, cx: &mut Context<Self>) {
        self.preferences.custom_personality_note = self
            .personality_note_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.persist_active_session();
        self.memory_notice = self
            .tr("已保存个性补充指令", "Saved custom personality note")
            .into();
        cx.notify();
    }

    pub(crate) fn scan_local_llm_providers(&mut self, cx: &mut Context<Self>) {
        if self.local_llm_scanning {
            return;
        }
        self.local_llm_scanning = true;
        self.local_llm_notice = self
            .tr("正在扫描本地 LLM 服务...", "Scanning local LLM endpoints...")
            .into();
        cx.notify();
        let worker = self
            .runtime
            .spawn(async move { pi_agent_core::discover_local_llm_providers().await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.local_llm_scanning = false;
                match res {
                    Ok(providers) => {
                        let model_count: usize =
                            providers.iter().map(|p| p.models.len()).sum();
                        this.local_llm_notice = if this.language == Language::Chinese {
                            format!(
                                "发现 {} 个本地服务，{} 个模型",
                                providers.len(),
                                model_count
                            )
                        } else {
                            format!(
                                "Discovered {} local endpoint(s) with {} model(s)",
                                providers.len(),
                                model_count
                            )
                        };
                        this.local_llm_providers = providers;
                    }
                    Err(err) => {
                        this.local_llm_notice = format!("Scan failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn activate_local_llm_model(
        &mut self,
        provider: &pi_agent_core::DiscoveredLocalProvider,
        model: &pi_agent_core::DiscoveredLocalModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model_identifier = model.id.clone();
        self.api_base = provider.base_url.clone();
        self.api_key.clear();
        let ch_id = self.provider_registry.add_channel(
            pi_agent_core::provider_registry::ChannelProfile {
                id: String::new(),
                name: format!("{} (Local)", provider.name),
                base_url: provider.base_url.clone(),
                wire_api: pi_agent_core::provider_registry::WireApi::ChatCompletions,
                enabled: true,
                source: pi_agent_core::provider_registry::ChannelSource::Preset,
                created_at: desktop_state::now(),
            },
            &[(model.id.as_str(), model.id.as_str())],
        );
        let key = pi_agent_core::provider_registry::model_key_for(
            &pi_agent_core::provider_registry::ModelSource::Channel { channel_id: ch_id },
            &model.id,
        );
        self.provider_registry.set_active_model_by_key(&key);
        self.save_provider_registry();
        self.settings_base_input.update(cx, |i, cx| {
            i.set_value(provider.base_url.clone(), window, cx);
        });
        self.settings_model_input.update(cx, |i, cx| {
            i.set_value(model.id.clone(), window, cx);
        });
        self.preferences.api_base = Some(provider.base_url.clone());
        self.preferences.model = model.id.clone();
        self.persist_active_session();
        self.local_llm_notice = if self.language == Language::Chinese {
            format!("已切换到本地模型 {}", model.id)
        } else {
            format!("Switched to local model {}", model.id)
        };
        cx.notify();
    }

    pub(crate) fn toggle_thread_find(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.thread_find_open = !self.thread_find_open;
        if self.thread_find_open {
            self.thread_find_cursor = 0;
            let focus = self.thread_find_input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn close_thread_find(&mut self, cx: &mut Context<Self>) {
        self.thread_find_open = false;
        cx.notify();
    }

    pub(crate) fn thread_find_matching_ids_for_active(&self, cx: &App) -> Vec<String> {
        let query = self.thread_find_input.read(cx).value().to_string();
        thread_find_matching_ids(&self.session.messages, &query)
    }

    pub(crate) fn thread_find_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let matches = self.thread_find_matching_ids_for_active(cx);
        if matches.is_empty() {
            self.thread_find_cursor = 0;
            cx.notify();
            return;
        }
        let len = matches.len() as isize;
        let next = (self.thread_find_cursor as isize + delta).rem_euclid(len) as usize;
        self.thread_find_cursor = next;
        let target_id = matches[next].clone();
        let total = self
            .session
            .messages
            .iter()
            .filter(|m| m.role != pi_agent_core::Role::System)
            .count();
        if let Some(row_idx) = self
            .session
            .messages
            .iter()
            .filter(|m| m.role != pi_agent_core::Role::System)
            .position(|m| m.id == target_id)
        {
            let tail_start = total.saturating_sub(self.transcript_visible_limit);
            if row_idx < tail_start {
                self.transcript_window_anchor = Some(row_idx);
            } else {
                self.transcript_window_anchor = None;
            }
            let (window_start, _) = workbench::compute_transcript_window(
                total,
                self.transcript_visible_limit,
                self.transcript_window_anchor,
            );
            let banner_offset = usize::from(
                window_start > 0
                    || self.transcript_visible_limit > workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT
                    || self.transcript_window_anchor.is_some(),
            );
            self.scroll_pinned = false;
            self.transcript_list
                .scroll_to_reveal_item(row_idx.saturating_sub(window_start) + banner_offset);
        }
        cx.notify();
    }

    fn decode_preview_image(path: &str, bytes: Vec<u8>) -> Option<Arc<gpui_kit::Image>> {
        let ext = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let format = match ext.as_str() {
            "png" => gpui_kit::ImageFormat::Png,
            "jpg" | "jpeg" => gpui_kit::ImageFormat::Jpeg,
            "webp" => gpui_kit::ImageFormat::Webp,
            "gif" => gpui_kit::ImageFormat::Gif,
            _ => return None,
        };
        Some(Arc::new(gpui_kit::Image::from_bytes(format, bytes)))
    }

    pub(crate) fn refresh_review_image_diff_if_needed(&mut self, cx: &mut Context<Self>) {
        let selected = self.review.selected.clone();
        if selected == self.review_image_path {
            return;
        }
        self.review_image_path = selected.clone();
        self.review_image_before = None;
        self.review_image_after = None;
        let Some(rel) = selected else {
            return;
        };
        if !crate::review::is_previewable_image_path(&rel) {
            return;
        }
        let root = self.active_workspace_dir();
        let rel_task = rel.clone();
        let worker = self.runtime.spawn(async move {
            let before = crate::review::load_git_head_image_bytes(&root, &rel_task).await;
            let after = crate::review::load_working_image_bytes(&root, &rel_task).await;
            (before, after)
        });
        cx.spawn(async move |this, cx| {
            if let Ok((before, after)) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    if this.review_image_path.as_deref() == Some(rel.as_str()) {
                        this.review_image_before =
                            before.and_then(|b| Self::decode_preview_image(&rel, b));
                        this.review_image_after =
                            after.and_then(|b| Self::decode_preview_image(&rel, b));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn toggle_wt_setup_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.wt_setup_editor_open = !self.wt_setup_editor_open;
        if self.wt_setup_editor_open {
            let root = self.active_workspace_dir();
            let (_path, content) = pi_agent_core::worktree::read_worktree_setup_script(&root);
            self.wt_setup_script_input
                .update(cx, |i, cx| i.set_value(content, window, cx));
        }
        cx.notify();
    }

    pub(crate) fn save_wt_setup_script(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        let content = self.wt_setup_script_input.read(cx).value().to_string();
        match pi_agent_core::worktree::write_worktree_setup_script(&root, &content) {
            Ok(path) => {
                self.wt_setup_notice = format!("Saved {}", path.display());
            }
            Err(err) => {
                self.wt_setup_notice = format!("Save failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub(crate) fn test_run_wt_setup_script(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        self.save_wt_setup_script(cx);
        let Some(script_path) = pi_agent_core::worktree::find_worktree_setup_script(&root) else {
            self.wt_setup_notice = self
                .tr("未找到 worktree-setup.sh", "worktree-setup.sh not found")
                .into();
            cx.notify();
            return;
        };
        let worker = self.runtime.spawn(async move {
            let out = tokio::process::Command::new("sh")
                .arg(&script_path)
                .current_dir(&root)
                .output()
                .await?;
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            Ok::<_, anyhow::Error>((out.status.success(), stdout, stderr))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok((ok, out, err))) => {
                        let snippet = if err.trim().is_empty() { out } else { err };
                        let first_line = snippet.lines().next().unwrap_or("").trim();
                        this.wt_setup_notice = if ok {
                            format!("Test run OK: {first_line}")
                        } else {
                            format!("Test run failed: {first_line}")
                        };
                    }
                    Ok(Err(err)) => {
                        this.wt_setup_notice = format!("Test run error: {err:#}");
                    }
                    Err(err) => {
                        this.wt_setup_notice = format!("Task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn capture_region_screenshot_to_composer(&mut self, cx: &mut Context<Self>) {
        self.status_message = self
            .tr("请在屏幕上框选截图区域...", "Select a screen region to capture...")
            .into();
        cx.notify();
        let worker = self
            .runtime
            .spawn_blocking(crate::screenshot_capture::capture_region_screenshot);
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(Some(attachment))) => {
                        let list = this
                            .draft_images
                            .entry(this.session.id.clone())
                            .or_default();
                        if list.len() >= 6 {
                            this.run_error = Some(
                                this.tr(
                                    "单条消息最多附加 6 张图片。",
                                    "A maximum of 6 images can be attached per message.",
                                )
                                .into(),
                            );
                        } else {
                            list.push(attachment);
                            this.persist_active_session();
                            this.status_message = this
                                .tr(
                                    "已附加框选截图到消息",
                                    "Attached region screenshot to composer",
                                )
                                .into();
                        }
                    }
                    Ok(Ok(None)) => {
                        this.status_message =
                            this.tr("已取消截图", "Screenshot cancelled").into();
                    }
                    Ok(Err(err)) => {
                        this.status_message = format!("Screenshot failed: {err:#}");
                    }
                    Err(err) => {
                        this.status_message = format!("Screenshot task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn set_sidebar_tag_filter(
        &mut self,
        tag: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_tag_filter == tag {
            self.sidebar_tag_filter = None;
        } else {
            self.sidebar_tag_filter = tag;
        }
        cx.notify();
    }

    pub(crate) fn open_tag_editor_for_session(
        &mut self,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tag_editor_session_id.as_deref() == Some(session_id.as_str()) {
            self.tag_editor_session_id = None;
        } else {
            self.tag_editor_session_id = Some(session_id);
            let focus = self.tag_input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn add_tag_from_input(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.tag_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let tags = self
            .preferences
            .session_tags
            .entry(session_id.to_string())
            .or_default();
        if !tags.iter().any(|t| t.eq_ignore_ascii_case(&raw)) {
            tags.push(raw);
            self.persist_active_session();
        }
        self.tag_input.update(cx, |i, cx| i.clean(window, cx));
        cx.notify();
    }

    pub(crate) fn remove_session_tag(
        &mut self,
        session_id: &str,
        tag: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(tags) = self.preferences.session_tags.get_mut(session_id) {
            tags.retain(|t| t != tag);
            if tags.is_empty() {
                self.preferences.session_tags.remove(session_id);
            }
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn toggle_sidebar_batch_mode(&mut self, cx: &mut Context<Self>) {
        self.sidebar_batch_mode = !self.sidebar_batch_mode;
        if !self.sidebar_batch_mode {
            self.sidebar_selected_ids.clear();
        }
        cx.notify();
    }

    pub(crate) fn toggle_sidebar_selected(&mut self, session_id: String, cx: &mut Context<Self>) {
        if !self.sidebar_selected_ids.remove(&session_id) {
            self.sidebar_selected_ids.insert(session_id);
        }
        cx.notify();
    }

    pub(crate) fn archive_selected_sessions(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_selected_ids.is_empty() {
            return;
        }
        let ids: Vec<String> = self.sidebar_selected_ids.iter().cloned().collect();
        let mut changed = 0usize;
        for id in ids {
            if let Some(session) = self.session_mut(&id) {
                if !session.archived {
                    session.archived = true;
                    changed += 1;
                }
            }
        }
        self.sidebar_selected_ids.clear();
        self.sidebar_batch_mode = false;
        if changed > 0 {
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
        }
        self.status_message = if self.language == Language::Chinese {
            format!("已批量归档 {changed} 个会话")
        } else {
            format!("Archived {changed} selected thread(s)")
        };
        cx.notify();
    }

    pub(crate) fn refresh_git_hook_status(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        self.git_hook_status = pi_agent_core::git_hooks::inspect_git_hooks(&root);
        cx.notify();
    }

    pub(crate) fn toggle_git_hook_secrets(&mut self, cx: &mut Context<Self>) {
        self.git_hook_secrets = !self.git_hook_secrets;
        cx.notify();
    }

    pub(crate) fn install_managed_pre_commit_hook(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        let cmd = self.git_hook_cmd_input.read(cx).value().trim().to_string();
        match pi_agent_core::git_hooks::install_pre_commit_hook(
            &root,
            self.git_hook_secrets,
            &cmd,
        ) {
            Ok(path) => {
                self.git_hook_status = pi_agent_core::git_hooks::inspect_git_hooks(&root);
                self.git_hook_notice = format!("Installed {}", path.display());
            }
            Err(err) => {
                self.git_hook_notice = format!("Install failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub(crate) fn uninstall_managed_pre_commit_hook(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        match pi_agent_core::git_hooks::uninstall_pre_commit_hook(&root) {
            Ok(true) => {
                self.git_hook_status = pi_agent_core::git_hooks::inspect_git_hooks(&root);
                self.git_hook_notice = self
                    .tr("已移除托管的 pre-commit 钩子", "Uninstalled managed pre-commit hook")
                    .into();
            }
            Ok(false) => {
                self.git_hook_notice = self
                    .tr(
                        "未检测到 Codex Native 托管的钩子",
                        "No Codex Native managed hook to remove",
                    )
                    .into();
            }
            Err(err) => {
                self.git_hook_notice = format!("Uninstall failed: {err:#}");
            }
        }
        cx.notify();
    }

    // ── Phase 3: AI Review, Branching, Visual Comments, Split-Pane, IDE Bridge, Cross-Import, PR Lifecycle, Budget/Routing, MCP Inspector & Git/Automation Controls ──

    pub fn run_structured_ai_review(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let ws = self.active_workspace_dir();
        let diff = match pi_agent_core::collect_git_diff_for_review(&ws, None, false) {
            Ok(d) if !d.trim().is_empty() => d,
            Ok(_) => {
                self.ai_review_notice = self
                    .tr(
                        "当前工作区与暂存区没有检测到代码变更。",
                        "No unstaged or staged diff found in workspace.",
                    )
                    .into();
                self.right_panel_tab = RightPanelTab::Diff;
                self.review_visible = true;
                cx.notify();
                return;
            }
            Err(err) => {
                self.ai_review_notice = format!("AI review diff error: {err:#}");
                self.right_panel_tab = RightPanelTab::Diff;
                self.review_visible = true;
                cx.notify();
                return;
            }
        };
        self.right_panel_tab = RightPanelTab::Diff;
        self.review_visible = true;
        self.ai_review_findings.clear();
        self.ai_review_session_id = Some(self.session.id.clone());
        self.ai_review_notice = self
            .tr(
                "正在运行结构化 AI 代码审查...",
                "Running structured AI code review...",
            )
            .into();
        let prompt = pi_agent_core::build_structured_review_prompt(&diff);
        self.submit_prompt(prompt, cx);
    }

    pub fn jump_to_ai_review_finding(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(finding) = self.ai_review_findings.get(index).cloned() else {
            return;
        };
        self.right_panel_tab = RightPanelTab::Diff;
        self.review_visible = true;
        self.review.selected = Some(finding.file.clone());
        self.review_highlight_line = Some((finding.file, finding.line.max(1)));
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn fix_ai_review_finding(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(f) = self.ai_review_findings.get(index).cloned() else {
            return;
        };
        if self.is_executing {
            return;
        }
        let suggestion_block = if f.suggestion.trim().is_empty() {
            String::new()
        } else {
            format!("\nSuggested fix:\n{}", f.suggestion.trim())
        };
        let prompt = format!(
            "Fix this AI review finding in `{}` around line {}:\n[{}] {}\n{}{}",
            f.file,
            f.line,
            f.severity.label(),
            f.title,
            f.body,
            suggestion_block
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn post_ai_review_finding_to_pr(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(f) = self.ai_review_findings.get(index).cloned() else {
            return;
        };
        let pr_number = self
            .active_pr_diff_number
            .or_else(|| self.gh_prs.first().map(|p| p.number));
        let body = if f.suggestion.trim().is_empty() {
            format!("[{}] {}\n\n{}", f.severity.label(), f.title, f.body)
        } else {
            format!(
                "[{}] {}\n\n{}\n\nSuggestion:\n{}",
                f.severity.label(),
                f.title,
                f.body,
                f.suggestion
            )
        };
        let Some(pr_num) = pr_number else {
            self.review.comments.push(crate::review::ReviewComment {
                id: desktop_state::new_id(),
                file_path: f.file,
                line_number: f.line.max(1),
                line_content: format!("[{}] {}", f.severity.label(), f.title),
                body,
            });
            self.ai_review_notice = self
                .tr(
                    "未检测到 Open PR，已添加到本地 Review 批注。",
                    "No open PR loaded; queued as local review comment.",
                )
                .into();
            cx.notify();
            return;
        };
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let comment = github::DraftPrReviewComment {
            path: f.file,
            line: f.line.max(1),
            body,
        };
        self.gh_loading = true;
        let worker = self.runtime.spawn_blocking(move || {
            github::submit_pr_review(
                &ws,
                pr_num,
                github::PrReviewEvent::Comment,
                "",
                &[comment],
                &proxy,
            )
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.ai_review_notice = format!("Posted finding to PR #{pr_num}");
                    }
                    Ok(Err(err)) => this.ai_review_notice = format!("PR post failed: {err:#}"),
                    Err(err) => this.ai_review_notice = format!("PR task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn dismiss_ai_review_finding(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.ai_review_findings.len() {
            self.ai_review_findings[index].dismissed = true;
            cx.notify();
        }
    }

    pub fn switch_message_branch(
        &mut self,
        anchor_index: usize,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        if let Some((cur, total)) = self.session.switch_branch_at(anchor_index, delta) {
            self.persist_active_session();
            self.status_message = if self.language == Language::Chinese {
                format!("已切换分支 {cur}/{total}")
            } else {
                format!("Switched message branch {cur}/{total}")
            };
            cx.notify();
        }
    }

    pub fn regenerate_assistant_message(&mut self, message_id: &str, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(pos) = self
            .session
            .messages
            .iter()
            .position(|m| m.id == message_id && m.role == pi_agent_core::Role::Assistant)
        else {
            return;
        };
        if self.editing_rewind_files {
            self.rewind_turn_files(message_id, cx);
        }
        self.session.fork_branch_at(pos, Vec::new());
        let sid = self.session.id.clone();
        self.restart_active_turn_for_regenerate(sid, cx);
    }

    pub fn capture_preview_snapshot_for_pins(&mut self, cx: &mut Context<Self>) {
        self.dev_server_notice = self
            .tr("请在屏幕框选本地预览截图...", "Select a preview region to annotate...")
            .into();
        cx.notify();
        let worker = self
            .runtime
            .spawn_blocking(crate::screenshot_capture::capture_region_screenshot);
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                use base64::Engine as _;
                match res {
                    Ok(Ok(Some(att))) => {
                        if let Ok(raw) =
                            base64::engine::general_purpose::STANDARD.decode(&att.data_base64)
                        {
                            this.preview_snapshot_image =
                                Self::decode_preview_image("preview.png", raw.clone());
                            this.preview_snapshot_bytes = Some(raw);
                            this.preview_pins.clear();
                            this.dev_server_notice = this
                                .tr("已捕获预览截图，可添加坐标批注。", "Captured snapshot; add pins below.")
                                .into();
                        }
                    }
                    Ok(Ok(None)) => {
                        this.dev_server_notice = this.tr("已取消截图", "Capture cancelled").into();
                    }
                    Ok(Err(err)) => {
                        this.dev_server_notice = format!("Capture error: {err:#}");
                    }
                    Err(err) => {
                        this.dev_server_notice = format!("Capture task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn add_preview_visual_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(raw) = self.preview_snapshot_bytes.as_ref() else {
            return;
        };
        let note = self
            .preview_pin_note_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if note.is_empty() {
            return;
        }
        let x_pct = self
            .preview_pin_x_input
            .read(cx)
            .value()
            .trim()
            .parse::<f32>()
            .unwrap_or(50.0)
            .clamp(0.0, 100.0);
        let y_pct = self
            .preview_pin_y_input
            .read(cx)
            .value()
            .trim()
            .parse::<f32>()
            .unwrap_or(50.0)
            .clamp(0.0, 100.0);
        let selector = self
            .preview_last_dom_hit
            .as_ref()
            .map(|h| h.selector.clone())
            .filter(|s| !s.is_empty());
        let element_text = self
            .preview_last_dom_hit
            .as_ref()
            .map(|h| h.text.clone())
            .filter(|s| !s.is_empty());
        self.preview_pins.push(pi_agent_core::VisualPin {
            x_norm: x_pct / 100.0,
            y_norm: y_pct / 100.0,
            note,
            selector,
            element_text,
        });
        match pi_agent_core::render_visual_pins_overlay(raw, &self.preview_pins, "png") {
            Ok(processed) => {
                self.preview_snapshot_image =
                    Self::decode_preview_image("preview.png", processed.bytes);
            }
            Err(err) => {
                self.dev_server_notice = format!("Pin render failed: {err:#}");
            }
        }
        self.preview_pin_note_input
            .update(cx, |i, cx| i.clean(window, cx));
        cx.notify();
    }

    pub fn clear_preview_visual_pins(&mut self, cx: &mut Context<Self>) {
        self.preview_pins.clear();
        if let Some(raw) = self.preview_snapshot_bytes.clone() {
            self.preview_snapshot_image = Self::decode_preview_image("preview.png", raw);
        }
        cx.notify();
    }

    pub fn send_preview_visual_comments_to_composer(&mut self, cx: &mut Context<Self>) {
        let Some(raw) = self.preview_snapshot_bytes.as_ref() else {
            return;
        };
        let annotated = match pi_agent_core::render_visual_pins_overlay(raw, &self.preview_pins, "png") {
            Ok(img) => img,
            Err(err) => {
                self.dev_server_notice = format!("Overlay error: {err:#}");
                cx.notify();
                return;
            }
        };
        use base64::Engine as _;
        let att = pi_agent_core::ImageAttachment {
            mime_type: annotated.mime_type,
            data_base64: base64::engine::general_purpose::STANDARD.encode(&annotated.bytes),
            width: Some(annotated.width),
            height: Some(annotated.height),
        };
        self.draft_images
            .entry(self.session.id.clone())
            .or_default()
            .push(att);
        let raw_url = self.preview_url_input.read(cx).value().trim().to_string();
        let url = if !raw_url.is_empty() {
            raw_url
        } else {
            self.dev_server
                .snapshot()
                .detected_url
                .unwrap_or_else(|| "http://localhost:3000".into())
        };
        let notes: Vec<String> = self
            .preview_pins
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let dom_hint = match &p.selector {
                    Some(sel) if !sel.is_empty() => format!(" [selector: `{sel}`]"),
                    _ => String::new(),
                };
                format!(
                    "#{} ({:.0}%, {:.0}%){}: {}",
                    i + 1,
                    p.x_norm * 100.0,
                    p.y_norm * 100.0,
                    dom_hint,
                    p.note
                )
            })
            .collect();
        let mut diag_tail = String::new();
        if !self.preview_console_errors.is_empty() {
            diag_tail.push_str(&format!(
                "\n\nConsole errors:\n- {}",
                self.preview_console_errors.join("\n- ")
            ));
        }
        if !self.preview_failed_requests.is_empty() {
            diag_tail.push_str(&format!(
                "\n\nFailed HTTP requests:\n- {}",
                self.preview_failed_requests.join("\n- ")
            ));
        }
        let prompt = format!(
            "Fix the visual UI issues marked on the attached preview screenshot (`{url}`):\n{}{}\n\nInspect the matching components/styles in this workspace and apply clean fixes.",
            if notes.is_empty() {
                "- Inspect annotated preview".to_string()
            } else {
                notes.join("\n")
            },
            diag_tail
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn toggle_split_pane_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        if self.split_session_id.as_deref() == Some(session_id.as_str()) {
            self.split_session_id = None;
        } else if session_id == self.session.id {
            if let Some(other) = self
                .conversations
                .iter()
                .find(|c| c.id != self.session.id)
                .map(|c| c.id.clone())
            {
                self.split_session_id = Some(other);
            } else {
                self.status_message = self
                    .tr(
                        "请先创建或选择另一个会话再开启分屏。",
                        "Create or choose another thread to open split pane.",
                    )
                    .into();
            }
        } else {
            self.split_session_id = Some(session_id);
        }
        cx.notify();
    }

    pub fn submit_split_pane_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(split_id) = self.split_session_id.clone() else {
            return;
        };
        let text = self.split_composer_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.split_composer_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.submit_prompt_for_session(split_id, text, Vec::new(), Vec::new(), Vec::new(), cx);
    }

    pub fn toggle_ide_context_attached(&mut self, cx: &mut Context<Self>) {
        self.ide_context_attached = !self.ide_context_attached;
        cx.notify();
    }

    pub fn clear_ide_context(&mut self, cx: &mut Context<Self>) {
        self.ide_context = None;
        self.ide_context_attached = false;
        self.notify_composer(cx);
    }

    pub fn copy_ide_bridge_snippet(&mut self, cx: &mut Context<Self>) {
        let ctx_path = pi_agent_core::default_ide_context_path();
        let snippet = format!(
            "# Write active editor selection/diagnostics to {}\n# Or send JSON-RPC `ide/context` to codex-harness.\ncat <<'JSON' > \"{}\"\n{{\n  \"editor\": \"vscode\",\n  \"workspace\": \"{}\",\n  \"active_file\": \"src/main.rs\",\n  \"cursor_line\": 1,\n  \"selection_text\": \"\",\n  \"diagnostics\": []\n}}\nJSON\n",
            ctx_path.display(),
            ctx_path.display(),
            self.active_workspace_dir().display()
        );
        cx.write_to_clipboard(ClipboardItem::new_string(snippet));
        self.ide_bridge_notice = self
            .tr(
                "已复制 IDE 桥接命令模板到剪贴板。",
                "Copied local IDE bridge command snippet to clipboard.",
            )
            .into();
        cx.notify();
    }

    pub fn import_claude_code_and_cursor_action(&mut self, cx: &mut Context<Self>) {
        if self.cross_import_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| ws.clone());
        self.cross_import_busy = true;
        self.cross_import_notice = self
            .tr(
                "正在扫描 Claude Code 与 Cursor/Windsurf 配置...",
                "Scanning Claude Code & Cursor/Windsurf configs...",
            )
            .into();
        let worker = self
            .runtime
            .spawn_blocking(move || pi_agent_core::discover_all_cross_tool_imports(&home, &ws));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.cross_import_busy = false;
                if let Ok(summary) = res {
                    let mut imported_sessions = 0usize;
                    let mut imported_mcp = 0usize;
                    for s in summary.claude_sessions {
                        if !this.session_history.contains_key(&s.id) && s.id != this.session.id {
                            let id = s.id.clone();
                            let title = s.title.clone();
                            this.session_summaries.insert(
                                id.clone(),
                                desktop_state::SessionSummary::from_session(&s),
                            );
                            this.session_history.insert(id.clone(), s);
                            this.conversations.push(ConversationItem {
                                id,
                                title,
                                is_active: false,
                            });
                            imported_sessions += 1;
                        }
                    }
                    for srv in summary.mcp_servers {
                        if !this
                            .preferences
                            .mcp_servers
                            .iter()
                            .any(|existing| existing.id == srv.id)
                        {
                            this.preferences.mcp_servers.push(srv);
                            imported_mcp += 1;
                        }
                    }
                    this.persist_active_session();
                    cx.emit(projects::ProjectEvent::RefreshTree);
                    this.cross_import_notice = if this.language == Language::Chinese {
                        format!("已导入 {imported_sessions} 个 Claude Code 会话与 {imported_mcp} 个 MCP 服务")
                    } else {
                        format!("Imported {imported_sessions} Claude Code session(s) & {imported_mcp} MCP server(s)")
                    };
                    this.status_message = this.cross_import_notice.clone();
                } else {
                    this.cross_import_notice = "Cross-tool import scan failed".into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn draft_pr_with_ai_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let base = self.pr_base_input.read(cx).value().trim().to_string();
        let base_ref = if base.is_empty() { "main".to_string() } else { base };
        let worker = self.runtime.spawn_blocking(move || {
            let branch = String::from_utf8_lossy(
                &std::process::Command::new("git")
                    .args(["rev-parse", "--abbrev-ref", "HEAD"])
                    .current_dir(&ws)
                    .output()
                    .map(|o| o.stdout)
                    .unwrap_or_default(),
            )
            .trim()
            .to_string();
            let log = String::from_utf8_lossy(
                &std::process::Command::new("git")
                    .args(["log", "-n", "12", "--oneline", &format!("{base_ref}..HEAD")])
                    .current_dir(&ws)
                    .output()
                    .map(|o| o.stdout)
                    .unwrap_or_default(),
            )
            .trim()
            .to_string();
            let stat = String::from_utf8_lossy(
                &std::process::Command::new("git")
                    .args(["diff", "--stat", &format!("{base_ref}...HEAD")])
                    .current_dir(&ws)
                    .output()
                    .map(|o| o.stdout)
                    .unwrap_or_default(),
            )
            .trim()
            .to_string();
            (branch, log, stat)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Ok((branch, log, stat)) = res {
                        let first_commit = log
                            .lines()
                            .next()
                            .and_then(|l| l.split_once(' ').map(|(_, msg)| msg.trim()))
                            .unwrap_or(branch.as_str());
                        let title = if first_commit.is_empty() {
                            format!("Changes from {branch}")
                        } else {
                            first_commit.to_string()
                        };
                        let body = format!(
                            "## Summary\n\nCommits:\n```text\n{}\n```\n\nDiffstat:\n```text\n{}\n```\n",
                            if log.is_empty() { "(local changes)".into() } else { log },
                            if stat.is_empty() { "(clean)".into() } else { stat }
                        );
                        this.pr_title_input.update(cx, |i, cx| {
                            i.set_value(title, window, cx);
                        });
                        this.pr_body_input.update(cx, |i, cx| {
                            i.set_value(body, window, cx);
                        });
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn create_github_pr_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gh_loading {
            return;
        }
        let title = self.pr_title_input.read(cx).value().trim().to_string();
        let body = self.pr_body_input.read(cx).value().trim().to_string();
        let base = self.pr_base_input.read(cx).value().trim().to_string();
        let draft = self.pr_draft_mode;
        if title.is_empty() {
            self.gh_error = self
                .tr("请填写 PR 标题", "Please enter a PR title")
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh_loading = true;
        self.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            github::push_and_create_pr(&ws, &base, &title, &body, draft, &proxy)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh_loading = false;
                    match res {
                        Ok(Ok(url)) => {
                            this.pr_create_open = false;
                            this.pr_title_input.update(cx, |i, cx| i.clean(window, cx));
                            this.pr_body_input.update(cx, |i, cx| i.clean(window, cx));
                            this.review_action_notice = format!("Created PR: {url}");
                            this.refresh_github_panel(cx);
                        }
                        Ok(Err(err)) => this.gh_error = err.to_string(),
                        Err(err) => this.gh_error = err.to_string(),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn merge_github_pr_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let strategy = self.pr_merge_strategy;
        self.gh_loading = true;
        self.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::merge_pr(&ws, pr_number, strategy, true, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_action_notice =
                            format!("Merged PR #{pr_number} ({})", strategy.label());
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh_error = err.to_string(),
                    Err(err) => this.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn load_pr_diff_into_review(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh_loading = true;
        self.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_pr_diff(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh_loading = false;
                match res {
                    Ok(Ok(diff)) => {
                        let files = crate::review::parse_pr_diff_files(&diff);
                        let first = files.first().map(|(p, _)| p.clone());
                        if let Some((_, first_diff)) = files.first() {
                            this.review.set_diff(first_diff.clone());
                        }
                        if let Some(ref p) = first {
                            this.review.selected = Some(p.clone());
                        }
                        this.active_pr_diff_number = Some(pr_number);
                        this.active_pr_diff_files = files;
                        this.active_pr_diff_selected = first;
                        this.right_panel_tab = RightPanelTab::Diff;
                        this.review_visible = true;
                    }
                    Ok(Err(err)) => this.gh_error = err.to_string(),
                    Err(err) => this.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn select_pr_diff_file(&mut self, file: String, cx: &mut Context<Self>) {
        if let Some((_, diff)) = self
            .active_pr_diff_files
            .iter()
            .find(|(p, _)| p == &file)
            .cloned()
        {
            self.active_pr_diff_selected = Some(file.clone());
            self.review.selected = Some(file);
            self.review.set_diff(diff);
            cx.notify();
        }
    }

    pub fn close_active_pr_diff(&mut self, cx: &mut Context<Self>) {
        self.active_pr_diff_number = None;
        self.active_pr_diff_files.clear();
        self.active_pr_diff_selected = None;
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn save_budget_and_routing_settings(&mut self, cx: &mut Context<Self>) {
        let parse_limit = |s: String| -> f64 {
            s.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| *v > 0.0 && v.is_finite())
                .unwrap_or(0.0)
        };
        self.preferences.budget.daily_usd_limit =
            parse_limit(self.budget_daily_input.read(cx).value().to_string());
        self.preferences.budget.session_usd_limit =
            parse_limit(self.budget_session_input.read(cx).value().to_string());
        self.preferences.budget.automation_usd_limit =
            parse_limit(self.budget_auto_input.read(cx).value().to_string());
        let fallback_models: Vec<String> = self
            .route_fallback_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        self.preferences.model_routing = desktop_state::ModelRoutingConfig {
            subagent_model: self.route_subagent_input.read(cx).value().trim().to_string(),
            compact_model: self.route_compact_input.read(cx).value().trim().to_string(),
            summary_model: self.route_summary_input.read(cx).value().trim().to_string(),
            fallback_models,
        };
        self.persist_active_session();
        self.budget_notice = self
            .tr(
                "预算护栏与分层模型路由已保存。",
                "Saved budget caps & tiered model routing.",
            )
            .into();
        cx.notify();
    }

    pub fn toggle_mcp_inspector(&mut self, server_id: String, cx: &mut Context<Self>) {
        if self.mcp_inspector_server_id.as_deref() == Some(server_id.as_str()) {
            self.mcp_inspector_server_id = None;
        } else {
            self.mcp_inspector_server_id = Some(server_id);
            self.mcp_inspector_output.clear();
        }
        cx.notify();
    }

    pub fn restart_mcp_server(&mut self, server_id: &str, cx: &mut Context<Self>) {
        let Some(cfg) = self
            .preferences
            .mcp_servers
            .iter()
            .find(|s| s.id == server_id)
            .cloned()
        else {
            return;
        };
        self.mcp_manager.disconnect_server(server_id);
        self.mount_mcp_preset(cfg, cx);
    }

    pub fn run_mcp_inspector_tool(&mut self, server_id: String, cx: &mut Context<Self>) {
        let tool_name = self
            .mcp_inspector_tool_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if tool_name.is_empty() {
            self.mcp_inspector_output = "Tool name is required.".into();
            cx.notify();
            return;
        }
        let args_raw = self.mcp_inspector_args_input.read(cx).value().to_string();
        let args: serde_json::Value = match serde_json::from_str(args_raw.trim()) {
            Ok(v) => v,
            Err(err) => {
                self.mcp_inspector_output = format!("Invalid JSON arguments: {err}");
                cx.notify();
                return;
            }
        };
        let mgr = self.mcp_manager.clone();
        self.mcp_inspector_output = "Calling MCP tool...".into();
        let worker = self
            .runtime
            .spawn(async move { mgr.call_server_tool(&server_id, &tool_name, args).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp_inspector_output = match res {
                    Ok(Ok(out)) => out.text,
                    Ok(Err(err)) => format!("Tool call error: {err:#}"),
                    Err(err) => format!("Task error: {err}"),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn bind_mcp_secret_env(
        &mut self,
        server_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let env_key = self
            .mcp_secret_env_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let secret_name = self
            .mcp_secret_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if env_key.is_empty() || secret_name.is_empty() {
            return;
        }
        if let Some(srv) = self
            .preferences
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == server_id)
        {
            srv.secret_env_bindings.insert(env_key, secret_name);
            self.persist_active_session();
            self.mcp_secret_env_key_input
                .update(cx, |i, cx| i.clean(window, cx));
            self.mcp_secret_name_input
                .update(cx, |i, cx| i.clean(window, cx));
            cx.notify();
        }
    }

    pub fn unbind_mcp_secret_env(
        &mut self,
        server_id: &str,
        env_key: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(srv) = self
            .preferences
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == server_id)
        {
            srv.secret_env_bindings.remove(env_key);
            self.persist_active_session();
            cx.notify();
        }
    }

    pub fn undo_last_commit_soft_action(&mut self, cx: &mut Context<Self>) {
        if self.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { crate::review::undo_last_commit_soft(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_action_notice = this
                            .tr("已软回退最近一次提交 (git reset --soft HEAD~1)", "Soft reset HEAD~1 complete")
                            .into();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_action_notice = format!("Undo failed: {err:#}"),
                    Err(err) => this.review_action_notice = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn amend_last_commit_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_action_busy {
            return;
        }
        let msg = self.review_commit_input.read(cx).value().trim().to_string();
        let ws = self.active_workspace_dir();
        self.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { crate::review::amend_commit(&ws, &msg).await });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_action_busy = false;
                    match res {
                        Ok(Ok(out)) => {
                            this.review_commit_input
                                .update(cx, |i, cx| i.clean(window, cx));
                            this.review_action_notice = if out.is_empty() {
                                "Amended last commit".into()
                            } else {
                                out
                            };
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => this.review_action_notice = format!("Amend failed: {err:#}"),
                        Err(err) => this.review_action_notice = format!("Task error: {err}"),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn preview_stash_diff_action(&mut self, reference: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let worker = self
            .runtime
            .spawn(async move { crate::review::stash_show_diff(&ws, &reference).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(diff)) => {
                        this.stash_diff_preview = if diff.trim().is_empty() {
                            "(empty stash diff)".into()
                        } else {
                            diff
                        };
                    }
                    Ok(Err(err)) => this.stash_diff_preview = format!("Stash diff error: {err:#}"),
                    Err(err) => this.stash_diff_preview = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Best-of-N Arena, CDP Visual Preview, CLI Handoff, Audit Log, Follow-Up Queue, IDE Extensions, PTY Direct Input, Diff Extensions & Team Config ──

    pub fn launch_best_of_n_arena(&mut self, prompt: String, cx: &mut Context<Self>) {
        let count = self.best_of_n.clamp(2, 4);
        let raw_models: Vec<String> = self
            .arena_models_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let base_model = self.effective_model_id();
        let arena_id = desktop_state::new_id();
        let started_at = desktop_state::now();
        let ws = self.active_workspace_dir();
        let is_git = pi_agent_core::worktree::is_git_repo(&ws);
        let mut candidates = Vec::new();

        for i in 0..count {
            let sid = format!("arena-{}-{i}", &arena_id[..arena_id.len().min(10)]);
            let label = format!("Agent #{}", i + 1);
            let model_id = raw_models
                .get(i)
                .cloned()
                .unwrap_or_else(|| base_model.clone());
            let mut session = Session::new(sid.clone(), format!("[Arena #{}/{}] {}", i + 1, count, prompt.chars().take(28).collect::<String>()));
            session.set_engine(self.preferences.engine);
            let mut wt_path = None;
            let mut wt_branch = None;
            let mut base_branch = None;
            if is_git {
                if let Ok(info) = pi_agent_core::worktree::create_thread_worktree(&ws, &sid) {
                    let _ = pi_agent_core::worktree::run_worktree_setup_script(&ws, &info.path);
                    session.worktree_path = Some(info.path.to_string_lossy().into_owned());
                    session.worktree_branch = Some(info.branch.clone());
                    session.base_branch = Some(info.base_branch.clone());
                    wt_path = Some(info.path);
                    wt_branch = Some(info.branch);
                    base_branch = Some(info.base_branch);
                }
            }
            self.session_summaries.insert(
                sid.clone(),
                desktop_state::SessionSummary::from_session(&session),
            );
            self.session_history.insert(sid.clone(), session);
            self.conversations.insert(
                0,
                ConversationItem {
                    id: sid.clone(),
                    title: format!("[Arena #{}] {}", i + 1, model_id),
                    is_active: false,
                },
            );
            candidates.push(desktop_state::ArenaCandidate {
                session_id: sid.clone(),
                label,
                model_id,
                worktree_path: wt_path,
                worktree_branch: wt_branch,
                base_branch,
                status: "running".into(),
                diff_summary: String::new(),
                tokens: 0,
                elapsed_secs: 0,
            });
            self.submit_prompt_for_session(
                sid,
                prompt.clone(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                cx,
            );
        }

        self.active_arena = Some(desktop_state::ArenaRun {
            id: arena_id,
            prompt,
            started_at,
            candidates,
        });
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    pub fn select_arena_winner_action(
        &mut self,
        winner_sid: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(arena) = self.active_arena.take() else {
            return;
        };
        let ws = self.active_workspace_dir();
        let mut applied_msg = String::new();
        for cand in &arena.candidates {
            if cand.session_id == winner_sid {
                if let (Some(wt), Some(base)) = (&cand.worktree_path, &cand.base_branch) {
                    match pi_agent_core::worktree::apply_worktree_to_base(wt, &ws, base) {
                        Ok(res) => {
                            applied_msg = format!(
                                "Applied winner {} ({} file(s)) to {base}",
                                cand.label, res.applied_files
                            );
                        }
                        Err(err) => {
                            applied_msg = format!("Winner selected, apply warning: {err:#}");
                        }
                    }
                }
            } else if let Some(wt) = &cand.worktree_path {
                let _ = pi_agent_core::worktree::remove_thread_worktree(
                    &ws,
                    wt,
                    cand.worktree_branch.as_deref(),
                    true,
                );
            }
        }
        if !applied_msg.is_empty() {
            self.status_message = applied_msg;
        }
        self.refresh_review(cx);
        self.activate_conversation(&winner_sid, window, cx);
    }

    pub fn dismiss_active_arena(&mut self, cx: &mut Context<Self>) {
        self.active_arena = None;
        cx.notify();
    }

    pub fn capture_cdp_preview_action(&mut self, cx: &mut Context<Self>) {
        if self.preview_cdp_busy {
            return;
        }
        let raw_url = self.preview_url_input.read(cx).value().trim().to_string();
        let url = if !raw_url.is_empty() {
            raw_url
        } else {
            self.dev_server
                .snapshot()
                .detected_url
                .unwrap_or_else(|| "http://localhost:3000".into())
        };
        let viewport = self.preview_viewport;
        let cdp_ep = Some(self.preferences.browser_cdp_url.trim().to_string())
            .filter(|s| !s.is_empty());
        self.preview_cdp_busy = true;
        self.dev_server_notice = format!("Capturing live CDP preview ({})...", viewport.label());
        let worker = self.runtime.spawn(async move {
            pi_agent_core::capture_cdp_preview(&url, viewport, cdp_ep.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.preview_cdp_busy = false;
                match res {
                    Ok(Ok(cap)) => {
                        this.preview_snapshot_image =
                            Self::decode_preview_image("cdp-preview.png", cap.png_bytes.clone());
                        this.preview_snapshot_bytes = Some(cap.png_bytes);
                        this.preview_console_errors = cap.console_errors;
                        this.preview_failed_requests = cap.failed_requests;
                        this.preview_pins.clear();
                        this.preview_last_dom_hit = None;
                        this.dev_server_notice = format!(
                            "CDP captured {} ({}x{}). Click directly on the preview canvas to pin & inspect DOM.",
                            cap.page_title, cap.width, cap.height
                        );
                    }
                    Ok(Err(err)) => {
                        this.dev_server_notice = format!("CDP capture failed: {err:#}");
                    }
                    Err(err) => {
                        this.dev_server_notice = format!("CDP task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn handle_preview_canvas_click(
        &mut self,
        x_norm: f32,
        y_norm: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let xn = x_norm.clamp(0.0, 1.0);
        let yn = y_norm.clamp(0.0, 1.0);
        self.preview_pin_x_input.update(cx, |i, cx| {
            i.set_value(format!("{:.0}", xn * 100.0), window, cx);
        });
        self.preview_pin_y_input.update(cx, |i, cx| {
            i.set_value(format!("{:.0}", yn * 100.0), window, cx);
        });
        let raw_url = self.preview_url_input.read(cx).value().trim().to_string();
        let url = if !raw_url.is_empty() {
            raw_url
        } else {
            self.dev_server
                .snapshot()
                .detected_url
                .unwrap_or_else(|| "http://localhost:3000".into())
        };
        let viewport = self.preview_viewport;
        let cdp_ep = Some(self.preferences.browser_cdp_url.trim().to_string())
            .filter(|s| !s.is_empty());
        let has_note = !self
            .preview_pin_note_input
            .read(cx)
            .value()
            .trim()
            .is_empty();
        if !has_note {
            let focus = self.preview_pin_note_input.focus_handle(cx);
            window.focus(&focus, cx);
        } else {
            self.add_preview_visual_pin(window, cx);
        }
        let worker = self.runtime.spawn(async move {
            pi_agent_core::inspect_cdp_element_at(&url, xn, yn, viewport, cdp_ep.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok(hit)) = res {
                    if !hit.selector.is_empty() {
                        this.dev_server_notice =
                            format!("DOM @ ({:.0}%, {:.0}%): `{}` {}", xn * 100.0, yn * 100.0, hit.selector, hit.text);
                        this.preview_last_dom_hit = Some(hit);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn handoff_session_to_cli_action(&mut self, cx: &mut Context<Self>) {
        let dir = pi_agent_core::default_shared_sessions_dir();
        if let Err(err) = pi_agent_core::save_shared_session(&dir, &self.session) {
            self.cli_handoff_notice = format!("CLI handoff failed: {err:#}");
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        let cmd = format!(
            "codex-cli resume {} --cd \"{}\"",
            self.session.id,
            ws.display()
        );
        cx.write_to_clipboard(ClipboardItem::new_string(cmd.clone()));
        self.cli_handoff_notice = if self.language == Language::Chinese {
            format!("已保存并复制终端接力命令：{cmd}")
        } else {
            format!("Saved & copied CLI resume command: {cmd}")
        };
        self.status_message = self.cli_handoff_notice.clone();
        cx.notify();
    }

    pub fn refresh_audit_log_action(&mut self, cx: &mut Context<Self>) {
        self.audit_entries =
            pi_agent_core::read_audit_entries(&pi_agent_core::default_audit_log_path(), 120);
        cx.notify();
    }

    pub fn export_audit_log_csv_action(&mut self, cx: &mut Context<Self>) {
        let entries =
            pi_agent_core::read_audit_entries(&pi_agent_core::default_audit_log_path(), 1000);
        let csv = pi_agent_core::export_audit_csv(&entries);
        cx.write_to_clipboard(ClipboardItem::new_string(csv.clone()));
        let out_path = self.active_workspace_dir().join(".codex-native").join("audit_export.csv");
        if let Some(parent) = out_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&out_path, csv);
        self.audit_notice = format!(
            "Exported {} audit entries to clipboard & {}",
            entries.len(),
            out_path.display()
        );
        cx.notify();
    }

    pub fn enqueue_follow_up_prompt(
        &mut self,
        mode: desktop_state::QueuedPromptMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.input_state.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input_state.update(cx, |i, cx| i.clean(window, cx));
        self.drafts.remove(&self.session.id);
        let sid = self.session.id.clone();
        if mode == desktop_state::QueuedPromptMode::SteerNow {
            if let Some(run) = self.active_runs.get(&sid) {
                if let Ok(mut q) = run.steer_queue.lock() {
                    q.push_back(text);
                }
                self.status_message = self
                    .tr("已注入 Steer 纠偏指令", "Injected Steer instruction")
                    .into();
                cx.notify();
                return;
            }
        }
        self.follow_up_queues
            .entry(sid)
            .or_default()
            .push(desktop_state::QueuedPromptItem {
                id: desktop_state::new_id(),
                text,
                mode,
            });
        cx.notify();
    }

    pub fn toggle_queue_item_mode(&mut self, item_id: &str, cx: &mut Context<Self>) {
        if let Some(list) = self.follow_up_queues.get_mut(&self.session.id) {
            if let Some(item) = list.iter_mut().find(|i| i.id == item_id) {
                item.mode = match item.mode {
                    desktop_state::QueuedPromptMode::AfterTurn => {
                        desktop_state::QueuedPromptMode::SteerNow
                    }
                    desktop_state::QueuedPromptMode::SteerNow => {
                        desktop_state::QueuedPromptMode::AfterTurn
                    }
                };
                cx.notify();
            }
        }
    }

    pub fn move_queue_item(&mut self, item_id: &str, delta: isize, cx: &mut Context<Self>) {
        if let Some(list) = self.follow_up_queues.get_mut(&self.session.id) {
            if let Some(pos) = list.iter().position(|i| i.id == item_id) {
                let target = (pos as isize + delta).clamp(0, list.len().saturating_sub(1) as isize)
                    as usize;
                if target != pos {
                    let item = list.remove(pos);
                    list.insert(target, item);
                    cx.notify();
                }
            }
        }
    }

    pub fn remove_queue_item(&mut self, item_id: &str, cx: &mut Context<Self>) {
        if let Some(list) = self.follow_up_queues.get_mut(&self.session.id) {
            list.retain(|i| i.id != item_id);
            cx.notify();
        }
    }

    pub fn run_queue_item_now(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        let extracted = self.follow_up_queues.get_mut(&sid).and_then(|list| {
            list.iter()
                .position(|i| i.id == item_id)
                .map(|idx| list.remove(idx))
        });
        let Some(item) = extracted else {
            return;
        };
        if let Some(run) = self.active_runs.get(&sid) {
            if let Ok(mut q) = run.steer_queue.lock() {
                q.push_back(item.text);
            }
            self.status_message = self
                .tr("已作为 Steer 指令立即注入运行中线程", "Injected queued item as Steer")
                .into();
        } else {
            self.submit_prompt(item.text, cx);
        }
        cx.notify();
    }

    pub fn install_ide_extension_action(
        &mut self,
        target: pi_agent_core::IdeExtensionTarget,
        cx: &mut Context<Self>,
    ) {
        match pi_agent_core::install_ide_bridge_extension(target) {
            Ok(dir) => {
                self.ide_ext_statuses = pi_agent_core::inspect_ide_bridge_extensions();
                self.ide_bridge_notice = format!("Installed {} bridge -> {}", target.label(), dir.display());
            }
            Err(err) => {
                self.ide_bridge_notice = format!("Install failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub fn uninstall_ide_extension_action(
        &mut self,
        target: pi_agent_core::IdeExtensionTarget,
        cx: &mut Context<Self>,
    ) {
        match pi_agent_core::uninstall_ide_bridge_extension(target) {
            Ok(removed) => {
                self.ide_ext_statuses = pi_agent_core::inspect_ide_bridge_extensions();
                self.ide_bridge_notice = if removed {
                    format!("Uninstalled {} bridge", target.label())
                } else {
                    format!("{} bridge not installed", target.label())
                };
            }
            Err(err) => {
                self.ide_bridge_notice = format!("Uninstall failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub fn copy_jetbrains_bridge_action(&mut self, cx: &mut Context<Self>) {
        let script = pi_agent_core::jetbrains_bridge_script();
        cx.write_to_clipboard(ClipboardItem::new_string(script));
        self.ide_bridge_notice = self
            .tr(
                "已复制 JetBrains External Tool 桥接脚本。",
                "Copied JetBrains External Tool bridge script.",
            )
            .into();
        cx.notify();
    }

    pub fn ask_ai_to_fix_terminal_output(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let tail = if let Some(tab) = self.pty_manager.active_tab() {
            tab.tail_plain_text(120)
        } else {
            self.session
                .messages
                .iter()
                .rev()
                .filter_map(|m| m.tool_result.as_ref())
                .filter(|t| t.name == "bash")
                .map(|t| t.output.clone())
                .next()
                .unwrap_or_default()
        };
        if tail.trim().is_empty() {
            return;
        }
        let prompt = format!(
            "Analyze and fix the errors in this terminal output:\n```text\n{}\n```",
            tail.chars().take(8000).collect::<String>()
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn toggle_terminal_split_tab(&mut self, cx: &mut Context<Self>) {
        if self.terminal_split_tab_id.is_some() {
            self.terminal_split_tab_id = None;
            cx.notify();
            return;
        }
        if self.pty_manager.tabs.len() < 2 {
            let cwd = self.active_workspace_dir();
            let _ = self.pty_manager.open_tab(&cwd);
            self.start_pty_poller(cx);
        }
        let active = self.pty_manager.active_tab_id.as_deref();
        if let Some(other) = self
            .pty_manager
            .tabs
            .iter()
            .find(|t| Some(t.id.as_str()) != active)
            .map(|t| t.id.clone())
        {
            self.terminal_split_tab_id = Some(other);
        }
        cx.notify();
    }

    pub fn handle_terminal_pty_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.pty_manager.active_tab() else {
            return;
        };
        let ks = &event.keystroke;
        if ks.modifiers.control {
            match ks.key.as_str() {
                "c" => {
                    let _ = tab.send_ctrl_c();
                }
                "d" => {
                    let _ = tab.send_ctrl_d();
                }
                "l" => {
                    let _ = tab.send_ctrl_l();
                }
                _ => return,
            }
            cx.notify();
            return;
        }
        if ks.modifiers.platform || ks.modifiers.alt {
            return;
        }
        match ks.key.as_str() {
            "enter" => {
                let _ = tab.write_bytes(b"\r");
            }
            "backspace" => {
                let _ = tab.write_bytes(b"\x7f");
            }
            "tab" => {
                let _ = tab.send_tab();
            }
            "up" => {
                let _ = tab.send_up_arrow();
            }
            "down" => {
                let _ = tab.send_down_arrow();
            }
            _ => {
                if let Some(ref ch) = ks.key_char {
                    let _ = tab.write_bytes(ch.as_bytes());
                } else if ks.key.len() == 1 {
                    let _ = tab.write_bytes(ks.key.as_bytes());
                } else {
                    return;
                }
            }
        }
        cx.notify();
    }

    pub fn set_review_custom_base(&mut self, base: Option<String>, cx: &mut Context<Self>) {
        self.review_custom_base_ref = base;
        self.review.mode = crate::review::ReviewMode::Branch;
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn toggle_review_inline_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_inline_edit_open {
            self.review_inline_edit_open = false;
            cx.notify();
            return;
        }
        let Some(rel) = self.review.selected.clone() else {
            return;
        };
        let full = self.active_workspace_dir().join(&rel);
        if let Ok(content) = fs::read_to_string(&full) {
            let clipped: String = content.chars().take(120_000).collect();
            self.review_inline_editor_input
                .update(cx, |i, cx| i.set_value(clipped, window, cx));
            self.review_inline_edit_open = true;
            cx.notify();
        }
    }

    pub fn save_review_inline_edit(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.review.selected.clone() else {
            return;
        };
        let content = self.review_inline_editor_input.read(cx).value().to_string();
        let ws = self.active_workspace_dir();
        let worker = self.runtime.spawn(async move {
            crate::review::save_review_file_content(&ws, &rel, &content).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.review_inline_edit_open = false;
                        this.review_action_notice = this
                            .tr("已保存行内文件编辑", "Saved inline review edit")
                            .into();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_action_notice = format!("Save failed: {err:#}"),
                    Err(err) => this.review_action_notice = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_team_config_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let Some(cfg) = pi_agent_core::load_team_config(&ws) else {
            self.team_config_notice = self
                .tr("未找到 .codex-native/team.toml", "No .codex-native/team.toml found in workspace")
                .into();
            cx.notify();
            return;
        };
        if !cfg.recommended_model.trim().is_empty() {
            self.project_overrides.model = Some(cfg.recommended_model.clone());
        }
        if let Some(sb) = cfg.sandbox_mode {
            self.project_overrides.sandbox_mode = Some(sb);
        }
        if !cfg.worktree_setup_script.trim().is_empty() {
            let _ = pi_agent_core::worktree::write_worktree_setup_script(
                &ws,
                &cfg.worktree_setup_script,
            );
        }
        for prefix in cfg.approval_allow_prefixes {
            let rule = pi_agent_core::ApprovalRule {
                id: format!("team-{}", prefix.replace(' ', "_")),
                tool: "bash".into(),
                pattern: prefix,
                action: pi_agent_core::ApprovalRuleAction::Allow,
                scope: pi_agent_core::ApprovalRuleScope::Project,
                enabled: true,
                source: pi_agent_core::ApprovalRuleSource::Local,
            };
            if !self
                .project_approval_rules
                .iter()
                .any(|r| r.pattern == rule.pattern && r.tool == rule.tool)
            {
                self.project_approval_rules.push(rule);
            }
        }
        let mut added_mcp = 0usize;
        for srv in cfg.mcp_servers {
            if !self
                .preferences
                .mcp_servers
                .iter()
                .any(|m| m.id == srv.id)
            {
                self.preferences.mcp_servers.push(srv);
                added_mcp += 1;
            }
        }
        self.persist_active_session();
        self.team_config_notice = format!(
            "Applied .codex-native/team.toml ({added_mcp} new MCP server(s))"
        );
        cx.notify();
    }

    pub fn export_team_config_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let (_, setup_script) = pi_agent_core::worktree::read_worktree_setup_script(&ws);
        let cfg = pi_agent_core::TeamWorkspaceConfig {
            recommended_model: self.effective_model_id(),
            sandbox_mode: Some(
                self.project_overrides
                    .sandbox_mode
                    .unwrap_or(self.preferences.sandbox_mode),
            ),
            worktree_setup_script: setup_script,
            approval_allow_prefixes: self
                .project_approval_rules
                .iter()
                .filter(|r| r.action == pi_agent_core::ApprovalRuleAction::Allow)
                .map(|r| r.pattern.clone())
                .collect(),
            mcp_servers: self.preferences.mcp_servers.clone(),
            skill_repos: vec![self.github_skill_repo_input.read(cx).value().trim().to_string()],
        };
        match pi_agent_core::save_team_config(&ws, &cfg) {
            Ok(path) => {
                self.team_config_notice =
                    format!("Exported sanitized team config -> {}", path.display());
            }
            Err(err) => {
                self.team_config_notice = format!("Export failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub fn search_github_skills_action(&mut self, cx: &mut Context<Self>) {
        if self.github_skill_busy {
            return;
        }
        let repo = self.github_skill_repo_input.read(cx).value().trim().to_string();
        if repo.is_empty() {
            return;
        }
        let proxy = self.preferences.proxy.clone();
        self.github_skill_busy = true;
        self.github_skill_notice = format!("Scanning {repo} for SKILL.md...");
        let worker = self
            .runtime
            .spawn(async move { pi_agent_core::discover_github_repo_skills(&repo, &proxy).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.github_skill_busy = false;
                match res {
                    Ok(Ok(list)) => {
                        this.github_skill_notice = format!("Found {} SKILL.md file(s)", list.len());
                        this.github_skill_results = list;
                    }
                    Ok(Err(err)) => {
                        this.github_skill_notice = format!("GitHub scan failed: {err:#}");
                    }
                    Err(err) => {
                        this.github_skill_notice = format!("Scan task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn install_github_skill_action(
        &mut self,
        entry: pi_agent_core::GitHubSkillEntry,
        cx: &mut Context<Self>,
    ) {
        let skills_root = self.active_workspace_dir().join(".codex").join("skills");
        let proxy = self.preferences.proxy.clone();
        self.github_skill_busy = true;
        let name = entry.name.clone();
        let worker = self.runtime.spawn(async move {
            pi_agent_core::install_github_skill(&entry, &skills_root, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.github_skill_busy = false;
                match res {
                    Ok(Ok(path)) => {
                        this.github_skill_notice =
                            format!("Installed skill `{name}` -> {}", path.display());
                        this.rebuild_skill_registry();
                    }
                    Ok(Err(err)) => {
                        this.github_skill_notice = format!("Install failed: {err:#}");
                    }
                    Err(err) => {
                        this.github_skill_notice = format!("Install task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn preview_cdp_interact_action(
        &mut self,
        action: pi_agent_core::CdpInteractionKind,
        cx: &mut Context<Self>,
    ) {
        if self.preview_cdp_busy {
            return;
        }
        let raw_url = self.preview_url_input.read(cx).value().trim().to_string();
        let url = if !raw_url.is_empty() {
            raw_url
        } else {
            self.dev_server
                .snapshot()
                .detected_url
                .unwrap_or_else(|| "http://localhost:3000".into())
        };
        let viewport = self.preview_viewport;
        let cdp_ep = Some(self.preferences.browser_cdp_url.trim().to_string())
            .filter(|s| !s.is_empty());
        self.preview_cdp_busy = true;
        let worker = self.runtime.spawn(async move {
            pi_agent_core::interact_cdp_preview(&url, viewport, action, cdp_ep.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.preview_cdp_busy = false;
                match res {
                    Ok(Ok(cap)) => {
                        this.preview_snapshot_image =
                            Self::decode_preview_image("cdp-live.png", cap.png_bytes.clone());
                        this.preview_snapshot_bytes = Some(cap.png_bytes);
                        this.preview_console_errors = cap.console_errors;
                        this.preview_failed_requests = cap.failed_requests;
                        this.dev_server_notice = format!("Live: {} ({})", cap.page_title, cap.page_url);
                    }
                    Ok(Err(err)) => {
                        this.dev_server_notice = format!("Live preview action failed: {err:#}");
                    }
                    Err(err) => {
                        this.dev_server_notice = format!("Live preview task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn preview_send_typed_text(
        &mut self,
        submit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.preview_type_input.read(cx).value().to_string();
        if text.is_empty() && !submit {
            return;
        }
        self.preview_type_input.update(cx, |inp, cx| inp.clean(window, cx));
        self.preview_cdp_interact_action(
            pi_agent_core::CdpInteractionKind::TypeText { text, submit },
            cx,
        );
    }

    pub fn toggle_preview_live_auto_refresh(&mut self, cx: &mut Context<Self>) {
        self.preview_live_auto_refresh = !self.preview_live_auto_refresh;
        cx.notify();
    }

    pub fn create_worktree_with_local_changes_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let new_id = desktop_state::new_id();
        match pi_agent_core::worktree::create_worktree_with_local_changes(&self.workspace_dir, &new_id) {
            Ok(info) => {
                let _ = pi_agent_core::worktree::run_worktree_setup_script(
                    &self.workspace_dir,
                    &info.path,
                );
                self.new_conversation(window, cx);
                self.session.worktree_path = Some(info.path.to_string_lossy().into_owned());
                self.session.worktree_branch = Some(info.branch.clone());
                self.session.base_branch = Some(info.base_branch);
                self.persist_active_session();
                self.refresh_worktrees_panel(cx);
                self.status_message = if self.language == Language::Chinese {
                    format!("已携带本地改动新建 Worktree：{}", info.branch)
                } else {
                    format!("Created worktree with local changes: {}", info.branch)
                };
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub fn rebase_worktree_panel_entry(
        &mut self,
        wt_path: PathBuf,
        base_branch: String,
        cx: &mut Context<Self>,
    ) {
        if self.worktree_loading {
            return;
        }
        self.worktree_loading = true;
        let base = if base_branch.trim().is_empty() {
            "main".to_string()
        } else {
            base_branch
        };
        let worker = self.runtime.spawn_blocking(move || {
            pi_agent_core::worktree::rebase_worktree_onto_base(&wt_path, &base)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.worktree_loading = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.wt_setup_notice = msg.clone();
                        this.status_message = msg;
                        this.refresh_worktrees_panel(cx);
                    }
                    Ok(Err(err)) => {
                        this.wt_setup_notice = err.to_string();
                    }
                    Err(err) => {
                        this.wt_setup_notice = err.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn merge_worktree_panel_entry(
        &mut self,
        wt_path: PathBuf,
        wt_branch: String,
        base_branch: String,
        strategy: pi_agent_core::worktree::WorktreeMergeStrategy,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace_dir.clone();
        match pi_agent_core::worktree::merge_worktree_to_base(
            &wt_path,
            &ws,
            &wt_branch,
            &base_branch,
            strategy,
            Some(&format!("merge: {wt_branch} -> {base_branch}")),
        ) {
            Ok(res) => {
                self.wt_setup_notice = res.summary.clone();
                self.status_message = res.summary;
                self.refresh_worktrees_panel(cx);
                self.refresh_review(cx);
            }
            Err(err) => {
                self.wt_setup_notice = err.to_string();
            }
        }
        cx.notify();
    }

    pub fn resolve_conflict_hunk_action(
        &mut self,
        rel_path: String,
        hunk_index: usize,
        choice: review::ConflictResolutionChoice,
        cx: &mut Context<Self>,
    ) {
        if self.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            crate::review::resolve_file_conflict_hunk(&ws, &rel_path, hunk_index, choice).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(remaining)) => {
                        this.review_action_notice = if remaining == 0 {
                            this.tr("所有冲突块已解决并暂存", "All hunks resolved & staged")
                                .into()
                        } else {
                            format!("Resolved hunk; {remaining} conflict hunk(s) left")
                        };
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn apply_review_diff_line(
        &mut self,
        hunk_idx: usize,
        line_idx: usize,
        cached: bool,
        reverse: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(file_path) = self.review.selected.clone() else {
            return;
        };
        let hunks = review::parse_unified_diff(&self.review.diff);
        let Some(hunk) = hunks.get(hunk_idx) else {
            return;
        };
        let Some(patch) = review::build_line_patch(&file_path, hunk, &[line_idx], reverse) else {
            return;
        };
        self.run_review_git_op(
            move |ws| async move { review::apply_hunk_patch(&ws, &patch, cached, reverse).await },
            cx,
        );
    }

    pub fn export_review_patch_action(&mut self, copy_only: bool, cx: &mut Context<Self>) {
        if self.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let mode = self.review.mode;
        let custom_base = self.review_custom_base_ref.clone();
        self.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            review::export_workspace_patch(&ws, mode, custom_base.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(patch)) => {
                        if patch.trim().is_empty() {
                            this.review_action_notice = this
                                .tr("当前范围无差异可导出", "No diff in current scope")
                                .into();
                        } else if copy_only {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(patch));
                            this.review_action_notice = this
                                .tr("已复制 .patch 到剪贴板", "Copied patch to clipboard")
                                .into();
                        } else {
                            let ws_dir = this.active_workspace_dir();
                            let file_name = format!("codex-review-{}.patch", desktop_state::now());
                            let out_path = ws_dir.join(&file_name);
                            match std::fs::write(&out_path, patch) {
                                Ok(()) => {
                                    this.review_action_notice = format!("Exported {file_name}");
                                }
                                Err(err) => {
                                    this.review_action_notice = format!("Export failed: {err}");
                                }
                            }
                        }
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn apply_clipboard_patch_action(&mut self, cx: &mut Context<Self>) {
        if self.review_action_busy {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            self.review_action_notice =
                self.tr("剪贴板为空", "Clipboard is empty").into();
            cx.notify();
            return;
        };
        let Some(patch_text) = item.text() else {
            self.review_action_notice =
                self.tr("剪贴板不含文本补丁", "Clipboard has no text patch").into();
            cx.notify();
            return;
        };
        let ws = self.active_workspace_dir();
        self.review_action_busy = true;
        let worker =
            self.runtime
                .spawn(async move { review::apply_raw_patch(&ws, &patch_text).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn preview_mcp_resource_action(
        &mut self,
        server_id: String,
        uri: String,
        cx: &mut Context<Self>,
    ) {
        let mgr = self.mcp_manager.clone();
        let sid = server_id.clone();
        let sid_bg = sid.clone();
        let uri_arg = uri.clone();
        self.mcp_inspector_server_id = Some(server_id);
        let worker = self
            .runtime
            .spawn(async move { mgr.read_resource(&sid_bg, &uri_arg).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(items)) => {
                        let body = items
                            .into_iter()
                            .filter_map(|c| c.text)
                            .collect::<Vec<_>>()
                            .join("\n---\n");
                        let clipped: String = body.chars().take(12_000).collect();
                        this.mcp_resource_preview = Some((sid, uri, clipped));
                    }
                    Ok(Err(err)) => {
                        this.mcp_resource_preview =
                            Some((sid, uri, format!("Resource read error: {err:#}")));
                    }
                    Err(err) => {
                        this.mcp_resource_preview =
                            Some((sid, uri, format!("Resource task error: {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn respond_mcp_elicitation_action(
        &mut self,
        accept: bool,
        cancel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut pending) = self.pending_mcp_elicitation.take() else {
            return;
        };
        let raw = self.mcp_elicitation_input.read(cx).value().trim().to_string();
        self.mcp_elicitation_input
            .update(cx, |inp, cx| inp.clean(window, cx));
        let response = if accept {
            let content = serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .filter(|v| v.is_object())
                .unwrap_or_else(|| serde_json::json!({ "value": raw }));
            pi_agent_core::McpElicitationResponse::accept(content)
        } else if cancel {
            pi_agent_core::McpElicitationResponse::cancel()
        } else {
            pi_agent_core::McpElicitationResponse::decline()
        };
        if let Some(tx) = pending.responder.take() {
            let _ = tx.send(response);
        }
        cx.notify();
    }

    pub fn respond_mcp_sampling_action(&mut self, approve: bool, cx: &mut Context<Self>) {
        let Some(mut pending) = self.pending_mcp_sampling.take() else {
            return;
        };
        let Some(responder) = pending.responder.take() else {
            cx.notify();
            return;
        };
        if !approve {
            let _ = responder.send(pi_agent_core::McpSamplingResponse {
                approved: false,
                model: String::new(),
                content: String::new(),
                stop_reason: None,
            });
            cx.notify();
            return;
        }
        let (mut model_cfg, extra_headers) = self.resolve_oneshot_model_config(None, 0.2);
        if let Some(max_tok) = pending.max_tokens {
            model_cfg.max_tokens = Some(max_tok.max(64));
        }
        let model_name = model_cfg.model.clone();
        let mut msgs = Vec::new();
        if let Some(sys) = pending.system_prompt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            msgs.push(pi_agent_core::Message::system(sys));
        }
        for m in pending.messages {
            let role = m.role.to_ascii_lowercase();
            if role == "assistant" {
                msgs.push(pi_agent_core::Message::assistant(m.content));
            } else {
                msgs.push(pi_agent_core::Message::user(m.content));
            }
        }
        self.mcp_notice = self
            .tr("正在执行 MCP Sampling 生成...", "Running MCP sampling completion...")
            .into();
        let srv_id = pending.server_id;
        let task = self.runtime.spawn(async move {
            let client = pi_agent_core::LlmClient::new().with_extra_headers(extra_headers);
            let (tx, _rx) = tokio::sync::mpsc::channel(16);
            client.stream_chat(&model_cfg, &msgs, None, tx).await
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let reply = match res {
                Ok(Ok(msg)) => pi_agent_core::McpSamplingResponse {
                    approved: true,
                    model: model_name,
                    content: msg.content,
                    stop_reason: Some("endTurn".into()),
                },
                _ => pi_agent_core::McpSamplingResponse {
                    approved: false,
                    model: model_name,
                    content: String::new(),
                    stop_reason: None,
                },
            };
            let ok = reply.approved;
            let _ = responder.send(reply);
            let _ = this.update(cx, |this, cx| {
                this.mcp_notice = if ok {
                    format!("MCP Sampling completed for {srv_id}")
                } else {
                    format!("MCP Sampling failed for {srv_id}")
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn steer_subagent_node(
        &mut self,
        workflow_id: String,
        node_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let msg = self.subagent_steer_input.read(cx).value().trim().to_string();
        if msg.is_empty() {
            return;
        }
        let ok = self
            .workflow_controls
            .steer_node(&workflow_id, &node_id, msg.clone());
        self.subagent_steer_input
            .update(cx, |inp, cx| inp.clean(window, cx));
        if ok {
            self.subagent_steer_target = None;
            self.status_message = format!("Steered {node_id}: {msg}");
        }
        cx.notify();
    }

    pub fn stop_subagent_node(
        &mut self,
        workflow_id: String,
        node_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.workflow_controls.stop_node(&workflow_id, &node_id) {
            self.status_message = format!("Stopped subagent {node_id}");
        }
        cx.notify();
    }

    pub fn revert_single_checkpoint_file_action(
        &mut self,
        turn_id: String,
        file_path: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let baseline = self
            .task_states
            .get(&self.session.id)
            .and_then(|s| s.rewind_records.get(&turn_id))
            .and_then(|r| r.files.iter().find(|f| f.path == file_path).cloned());
        let Some(base) = baseline else {
            return;
        };
        let rewind_root = self.active_workspace_dir();
        let single = pi_agent_core::rewind::TurnRewindRecord {
            turn_id: turn_id.clone(),
            files: vec![base],
            rewound: false,
        };
        match pi_agent_core::rewind::rewind_turn(&rewind_root, &single, false) {
            Ok(pi_agent_core::rewind::RewindOutcome::Restored { .. }) => {
                self.status_message = format!("Reverted {file_path}");
                self.refresh_review(cx);
            }
            Ok(pi_agent_core::rewind::RewindOutcome::Conflict { .. }) => {
                self.run_error = Some(format!("Cannot revert {file_path}: modified externally"));
            }
            Ok(pi_agent_core::rewind::RewindOutcome::Unrewoundable { reasons }) => {
                self.run_error = Some(reasons.join("; "));
            }
            Err(err) => self.run_error = Some(err.to_string()),
        }
        cx.notify();
    }

    pub fn submit_quick_ask_prompt(&mut self, prompt: String, cx: &mut Context<Self>) {
        if prompt.trim().is_empty() {
            return;
        }
        self.submit_prompt(prompt, cx);
        cx.notify();
    }

    pub fn start_voice_ptt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice_input.is_active() {
            return;
        }
        self.voice_prefix = Some(self.input_state.read(cx).value().to_string());
        if self.voice_input.start().is_ok() {
            self.voice_status = voice_input::VoiceStatus::Recording;
            self.status_message = self
                .tr("按住说话中 (Push-to-Talk)...", "Recording (Push-to-Talk)...")
                .into();
            self.poll_voice_events(window, cx);
        }
        cx.notify();
    }

    pub fn stop_voice_ptt(&mut self, cx: &mut Context<Self>) {
        if self.voice_input.is_active() {
            self.voice_status = voice_input::VoiceStatus::Transcribing;
            self.voice_input.stop();
            cx.notify();
        }
    }

    pub fn save_web_search_settings(&mut self, cx: &mut Context<Self>) {
        self.preferences.web_search_config.searxng_url =
            self.web_search_searxng_input.read(cx).value().trim().to_string();
        let brave = self.web_search_brave_input.read(cx).value().trim().to_string();
        self.preferences.web_search_config.brave_api_key =
            (!brave.is_empty()).then_some(brave);
        let tavily = self.web_search_tavily_input.read(cx).value().trim().to_string();
        self.preferences.web_search_config.tavily_api_key =
            (!tavily.is_empty()).then_some(tavily);
        self.schedule_save(cx);
        self.status_message = self
            .tr("联网搜索后端设置已保存", "Web search backend settings saved")
            .into();
        cx.notify();
    }

    pub fn start_timer(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.timer = Some(cx.spawn_in(window, async move |this, cx| {
            let mut tick: u64 = 0;
            let mut last_ide_mtime: Option<std::time::SystemTime> = None;
            let mut last_shared_dir_sig: u64 = 0;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                tick = tick.wrapping_add(1);
                let snap = match this.read_with(cx, |this, _| {
                    if this.storage_read_failed {
                        return None;
                    }
                    let has_git_commit_auto = this.automations.iter().any(|j| {
                        j.enabled
                            && j.trigger_kind == desktop_state::AutomationTriggerKind::GitCommit
                    });
                    let has_file_watch_auto = this.automations.iter().any(|j| {
                        j.enabled
                            && j.trigger_kind == desktop_state::AutomationTriggerKind::FileWatch
                    });
                    Some((
                        this.active_workspace_dir(),
                        this.ide_context.as_ref().map(|c| c.updated_at).unwrap_or(0),
                        has_git_commit_auto,
                        has_file_watch_auto,
                    ))
                }) {
                    Ok(Some(s)) => s,
                    Ok(None) => continue,
                    Err(_) => break,
                };
                let (ws_poll, prev_ide_ts, has_git_commit_auto, has_file_watch_auto) = snap;
                let check_shared = tick.is_multiple_of(3);
                let check_ws_probes =
                    tick.is_multiple_of(5) && (has_git_commit_auto || has_file_watch_auto);
                let bg = cx
                    .background_executor()
                    .spawn(async move {
                        let ide_path = pi_agent_core::default_ide_context_path();
                        let cur_ide_mtime = std::fs::metadata(&ide_path)
                            .and_then(|m| m.modified())
                            .ok();
                        let ide_snap = if cur_ide_mtime.is_some()
                            && (cur_ide_mtime != last_ide_mtime || prev_ide_ts == 0)
                        {
                            pi_agent_core::read_ide_context_snapshot(&ide_path)
                        } else {
                            None
                        };

                        let mut shared_sig = last_shared_dir_sig;
                        let mut shared_sessions = Vec::new();
                        if check_shared {
                            let shared_dir = pi_agent_core::default_shared_sessions_dir();
                            let mut sig = 0u64;
                            if let Ok(rd) = fs::read_dir(&shared_dir) {
                                use std::hash::{Hash, Hasher};
                                for entry in rd.flatten() {
                                    let mut h = std::collections::hash_map::DefaultHasher::new();
                                    entry.file_name().hash(&mut h);
                                    if let Ok(meta) = entry.metadata() {
                                        meta.len().hash(&mut h);
                                        if let Ok(mt) = meta.modified() {
                                            mt.duration_since(std::time::UNIX_EPOCH)
                                                .unwrap_or_default()
                                                .as_nanos()
                                                .hash(&mut h);
                                        }
                                    }
                                    sig = sig.wrapping_add(
                                        h.finish().rotate_left(7) ^ 0x9e37_79b9_7f4a_7c15,
                                    );
                                }
                            }
                            if sig != last_shared_dir_sig {
                                shared_sig = sig;
                                if sig != 0 {
                                    shared_sessions =
                                        pi_agent_core::list_shared_sessions(&shared_dir);
                                }
                            }
                        }

                        let mut git_head = String::new();
                        let mut watch_fp = 0u64;
                        if check_ws_probes {
                            if has_git_commit_auto {
                                git_head = std::process::Command::new("git")
                                    .args(["rev-parse", "HEAD"])
                                    .current_dir(&ws_poll)
                                    .output()
                                    .ok()
                                    .map(|o| {
                                        String::from_utf8_lossy(&o.stdout).trim().to_string()
                                    })
                                    .unwrap_or_default();
                            }
                            if has_file_watch_auto {
                                if let Ok(rd) = fs::read_dir(&ws_poll) {
                                    for entry in rd.flatten().take(40) {
                                        if let Ok(meta) = entry.metadata() {
                                            if let Ok(mt) = meta.modified() {
                                                watch_fp = watch_fp.wrapping_add(
                                                    mt.duration_since(std::time::UNIX_EPOCH)
                                                        .unwrap_or_default()
                                                        .as_secs(),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        (
                            cur_ide_mtime,
                            ide_snap,
                            shared_sig,
                            shared_sessions,
                            git_head,
                            watch_fp,
                        )
                    })
                    .await;
                last_ide_mtime = bg.0;
                last_shared_dir_sig = bg.2;
                let (_cur_ide_mtime, ide_snap, _shared_sig, shared_sessions, head_out, fp) = bg;

                if this
                    .update_in(cx, |this, _window, cx| {
                        if this.storage_read_failed {
                            return;
                        }
                        if let Some(snap) = ide_snap {
                            let prev_ts =
                                this.ide_context.as_ref().map(|c| c.updated_at).unwrap_or(0);
                            if snap.updated_at > prev_ts || this.ide_context.as_ref().is_none() {
                                if this.ide_context.is_none() {
                                    this.ide_context_attached = true;
                                }
                                this.ide_context = Some(snap);
                                this.notify_composer(cx);
                            }
                        }
                        for shared in shared_sessions {
                            if shared.id == this.session.id
                                && !this.is_executing
                                && shared.updated_at > this.session.updated_at
                            {
                                this.session.messages = shared.messages;
                                this.session.updated_at = shared.updated_at;
                                cx.notify();
                            } else if let Some(local) = this.session_history.get_mut(&shared.id) {
                                if !this.active_runs.contains_key(&shared.id)
                                    && shared.updated_at > local.updated_at
                                {
                                    local.messages = shared.messages;
                                    local.updated_at = shared.updated_at;
                                    cx.notify();
                                }
                            }
                        }
                        let now = desktop_state::now();
                        if tick.is_multiple_of(2)
                            && this.preview_live_auto_refresh
                            && !this.preview_cdp_busy
                            && this.review_visible
                            && this.right_panel_tab == RightPanelTab::Preview
                        {
                            this.capture_cdp_preview_action(cx);
                        }
                        if this.preferences.gist_sync.enabled
                            && this.preferences.gist_sync.auto_sync
                            && !this.gist_sync_busy
                            && this
                                .gist_sync_dirty_at
                                .is_some_and(|t| now.saturating_sub(t) >= 5)
                        {
                            this.gist_sync_dirty_at = None;
                            this.gist_sync_push_now(cx);
                        }
                        let ws = this.active_workspace_dir();
                        if check_ws_probes {
                            if has_git_commit_auto
                                && !head_out.is_empty()
                                && head_out != this.automation_git_head
                            {
                                let had_prev = !this.automation_git_head.is_empty();
                                this.automation_git_head = head_out.clone();
                                if had_prev {
                                    let idxs: Vec<usize> = this
                                        .automations
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, j)| {
                                            j.enabled
                                                && j.trigger_kind
                                                    == desktop_state::AutomationTriggerKind::GitCommit
                                        })
                                        .map(|(i, _)| i)
                                        .collect();
                                    for idx in idxs {
                                        this.automations[idx].last_event_cursor = head_out.clone();
                                        this.trigger_automation_job_with_context(
                                            idx,
                                            Some(format!("New Git commit: {head_out}")),
                                            cx,
                                        );
                                    }
                                }
                            }
                            if has_file_watch_auto
                                && fp != 0
                                && fp != this.automation_watch_fingerprint
                            {
                                let had_prev = this.automation_watch_fingerprint != 0;
                                this.automation_watch_fingerprint = fp;
                                if had_prev {
                                    let idxs: Vec<usize> = this
                                        .automations
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, j)| {
                                            j.enabled
                                                && j.trigger_kind
                                                    == desktop_state::AutomationTriggerKind::FileWatch
                                        })
                                        .map(|(i, _)| i)
                                        .collect();
                                    for idx in idxs {
                                        this.trigger_automation_job_with_context(
                                            idx,
                                            Some("Workspace file modification detected".into()),
                                            cx,
                                        );
                                    }
                                }
                            }
                        }
                        if let Some(index) = this.automations.iter().position(|job| {
                            job.enabled
                                && job.next_run <= now
                                && matches!(
                                    job.trigger_kind,
                                    desktop_state::AutomationTriggerKind::Schedule
                                        | desktop_state::AutomationTriggerKind::GitHubIssues
                                        | desktop_state::AutomationTriggerKind::GitHubPrComments
                                        | desktop_state::AutomationTriggerKind::GitHubCiFailed
                                )
                        }) {
                            let kind = this.automations[index].trigger_kind;
                            if kind == desktop_state::AutomationTriggerKind::Schedule {
                                this.trigger_automation_job(index, cx);
                            } else {
                                this.automations[index].next_run =
                                    this.automations[index].next_run_after(now);
                                let filter = this.automations[index].trigger_filter.clone();
                                let cursor = this.automations[index].last_event_cursor.clone();
                                let auto_id = this.automations[index].id.clone();
                                let ws_poll = ws.clone();
                                let proxy = this.preferences.proxy.clone();
                                let worker = this.runtime.spawn_blocking(move || {
                                    github::poll_github_automation_event(
                                        &ws_poll, kind, &filter, &cursor, &proxy,
                                    )
                                });
                                cx.spawn(async move |this_weak, cx| {
                                    if let Ok(Ok(Some((new_cursor, ctx)))) = worker.await {
                                        let _ = this_weak.update(cx, |this, cx| {
                                            if let Some(pos) =
                                                this.automations.iter().position(|j| j.id == auto_id)
                                            {
                                                this.automations[pos].last_event_cursor =
                                                    new_cursor;
                                                this.trigger_automation_job_with_context(
                                                    pos,
                                                    Some(ctx),
                                                    cx,
                                                );
                                            }
                                        });
                                    }
                                })
                                .detach();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

pub(crate) fn mark_all_inbox_items_read(
    items: &mut [desktop_state::AutomationInboxItem],
) -> usize {
    let mut changed = 0usize;
    for item in items.iter_mut() {
        if !item.archived && item.unread {
            item.unread = false;
            changed += 1;
        }
    }
    changed
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SavedSessionWatermark {
    pub(crate) header_sig: u64,
    pub(crate) msg_count: usize,
    pub(crate) prefix_sig: u64,
    pub(crate) last_msg_sig: u64,
    pub(crate) journal_entries: usize,
}

impl SavedSessionWatermark {
    pub(crate) fn for_session(s: &Session) -> Self {
        Self::for_session_with_journal(s, 0)
    }

    pub(crate) fn for_session_with_journal(s: &Session, journal_entries: usize) -> Self {
        let count = s.messages.len();
        let prefix_sig = if count > 1 {
            session_prefix_sig(&s.messages[..count - 1])
        } else {
            0
        };
        let last_msg_sig = s
            .messages
            .last()
            .map(|m| single_msg_sig(count - 1, m))
            .unwrap_or(0);
        Self {
            header_sig: session_header_sig(s),
            msg_count: count,
            prefix_sig,
            last_msg_sig,
            journal_entries,
        }
    }
}

fn single_msg_sig(idx: usize, m: &Message) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    idx.hash(&mut h);
    m.id.hash(&mut h);
    std::mem::discriminant(&m.role).hash(&mut h);
    m.content.len().hash(&mut h);
    m.reasoning.as_ref().map(|r| r.len()).hash(&mut h);
    m.tool_calls.as_ref().map(|c| c.len()).hash(&mut h);
    m.tool_result
        .as_ref()
        .map(|r| (&r.tool_call_id, r.output.len(), r.is_error))
        .hash(&mut h);
    m.timestamp.hash(&mut h);
    h.finish()
}

fn session_prefix_sig(messages: &[Message]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    messages.len().hash(&mut h);
    for (idx, m) in messages.iter().enumerate() {
        single_msg_sig(idx, m).hash(&mut h);
    }
    h.finish()
}

fn session_header_sig(s: &Session) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.id.hash(&mut h);
    s.created_at.hash(&mut h);
    std::mem::discriminant(&s.engine).hash(&mut h);
    std::mem::discriminant(&s.source).hash(&mut h);
    s.codex_thread_id.hash(&mut h);
    s.parent_session_id.hash(&mut h);
    s.schema_version.hash(&mut h);
    s.raw_events.len().hash(&mut h);
    s.branch_points.len().hash(&mut h);
    if let Some(bp) = s.branch_points.last() {
        bp.anchor_index.hash(&mut h);
        bp.branches.len().hash(&mut h);
        bp.active_branch.hash(&mut h);
    }
    s.worktree_path.hash(&mut h);
    s.worktree_branch.hash(&mut h);
    s.base_branch.hash(&mut h);
    s.pinned.hash(&mut h);
    s.archived.hash(&mut h);
    s.remote_sandbox_id.hash(&mut h);
    s.remote_sandbox_endpoint.hash(&mut h);
    s.cwd.hash(&mut h);
    s.git_branch.hash(&mut h);
    s.model.hash(&mut h);
    s.model_provider.hash(&mut h);
    s.codex_project_id.hash(&mut h);
    h.finish()
}

pub(crate) fn session_change_sig(s: &Session) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.id.hash(&mut h);
    s.title.hash(&mut h);
    s.created_at.hash(&mut h);
    s.updated_at.hash(&mut h);
    s.messages.len().hash(&mut h);
    std::mem::discriminant(&s.engine).hash(&mut h);
    std::mem::discriminant(&s.source).hash(&mut h);
    s.codex_thread_id.hash(&mut h);
    s.parent_session_id.hash(&mut h);
    s.schema_version.hash(&mut h);
    s.raw_events.len().hash(&mut h);
    s.branch_points.len().hash(&mut h);
    if let Some(bp) = s.branch_points.last() {
        bp.anchor_index.hash(&mut h);
        bp.branches.len().hash(&mut h);
        bp.active_branch.hash(&mut h);
    }
    s.worktree_path.hash(&mut h);
    s.worktree_branch.hash(&mut h);
    s.base_branch.hash(&mut h);
    s.pinned.hash(&mut h);
    s.archived.hash(&mut h);
    s.remote_sandbox_id.hash(&mut h);
    s.remote_sandbox_endpoint.hash(&mut h);
    s.cwd.hash(&mut h);
    s.git_branch.hash(&mut h);
    s.model.hash(&mut h);
    s.model_provider.hash(&mut h);
    s.codex_project_id.hash(&mut h);
    for idx in [0usize, s.messages.len() / 2, s.messages.len().saturating_sub(1)] {
        if let Some(m) = s.messages.get(idx) {
            idx.hash(&mut h);
            m.id.hash(&mut h);
            m.content.len().hash(&mut h);
            m.reasoning.as_ref().map(|r| r.len()).hash(&mut h);
            m.tool_calls.as_ref().map(|c| c.len()).hash(&mut h);
            m.tool_result
                .as_ref()
                .map(|r| (&r.tool_call_id, r.output.len(), r.is_error))
                .hash(&mut h);
            m.timestamp.hash(&mut h);
        }
    }
    h.finish()
}

pub(crate) fn thread_find_matching_ids(
    messages: &[pi_agent_core::Message],
    query: &str,
) -> Vec<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    messages
        .iter()
        .filter(|m| m.role != pi_agent_core::Role::System)
        .filter(|m| {
            m.content.to_lowercase().contains(&q)
                || m.reasoning
                    .as_deref()
                    .is_some_and(|r| r.to_lowercase().contains(&q))
                || m.tool_calls.as_deref().is_some_and(|calls| {
                    calls
                        .iter()
                        .any(|t| t.name.to_lowercase().contains(&q))
                })
                || m.tool_result
                    .as_ref()
                    .is_some_and(|res| res.output.to_lowercase().contains(&q))
        })
        .map(|m| m.id.clone())
        .collect()
}

pub(crate) fn archive_read_inbox_items_vec(
    items: &mut [desktop_state::AutomationInboxItem],
) -> usize {
    let mut changed = 0usize;
    for item in items.iter_mut() {
        if !item.archived && !item.unread {
            item.archived = true;
            changed += 1;
        }
    }
    changed
}

pub(crate) fn push_nav_history(stack: &mut Vec<String>, id: &str) {
    if stack.last().is_some_and(|last| last == id) {
        return;
    }
    stack.push(id.to_string());
    if stack.len() > 50 {
        let excess = stack.len() - 50;
        stack.drain(..excess);
    }
}

impl PiDesktopApp {
    pub fn refresh_lsp_diagnostics_action(&mut self, cx: &mut Context<Self>) {
        if self.lsp_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let mgr = self
            .lsp_manager
            .clone()
            .filter(|m| m.workspace_dir() == ws.as_path())
            .unwrap_or_else(|| {
                let m = Arc::new(pi_agent_core::lsp::LspManager::new(ws.clone()));
                self.lsp_manager = Some(Arc::clone(&m));
                m
            });
        let target_file = self.review.selected.clone();
        self.lsp_loading = true;
        cx.notify();
        let task = self.runtime.spawn(async move {
            let servers = mgr.available_servers();
            let diags = mgr.diagnostics(target_file.as_deref()).await.unwrap_or_default();
            let lsp_syms = mgr.workspace_symbols("").await.unwrap_or_default();
            (servers, diags, lsp_syms)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((servers, diags, lsp_syms)) = res {
                    this.lsp_servers = servers;
                    this.lsp_diagnostics = diags;
                    if !lsp_syms.is_empty() {
                        let prev = std::mem::take(&mut this.workspace_symbols);
                        this.workspace_symbols =
                            workbench::mentions::merge_lsp_symbols(prev, &lsp_syms, "");
                    }
                }
                this.lsp_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn jump_to_lsp_diagnostic_action(
        &mut self,
        file: String,
        line: u32,
        cx: &mut Context<Self>,
    ) {
        self.right_panel_tab = RightPanelTab::Diff;
        self.review_visible = true;
        self.review.selected = Some(file.clone());
        self.review_highlight_line = Some((file, line.max(1) as usize));
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn apply_swarm_node_worktree_action(
        &mut self,
        worktree_path: String,
        cx: &mut Context<Self>,
    ) {
        let main_ws = self.active_workspace_dir();
        let wt = PathBuf::from(worktree_path);
        self.run_error = None;
        let task = self.runtime.spawn(async move {
            pi_agent_core::apply_swarm_worktree_patch(&main_ws, &wt).await
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        this.review_visible = true;
                        this.right_panel_tab = RightPanelTab::Diff;
                        this.worktree_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.run_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.run_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn remove_swarm_node_worktree_action(
        &mut self,
        worktree_path: String,
        branch_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let main_ws = self.active_workspace_dir();
        let wt = PathBuf::from(worktree_path);
        let task = self.runtime.spawn(async move {
            pi_agent_core::cleanup_swarm_worktree(&main_ws, &wt, branch_name.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.worktree_notice = this
                            .tr("已清理子智能体 Worktree", "Cleaned up swarm worker worktree")
                            .into();
                    }
                    Ok(Err(err)) => {
                        this.run_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.run_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_context_xray_action(&mut self, cx: &mut Context<Self>) {
        self.context_xray_open = !self.context_xray_open;
        self.notify_composer(cx);
    }

    pub fn toggle_instruction_label_action(&mut self, label: String, cx: &mut Context<Self>) {
        if !self.disabled_instruction_labels.insert(label.clone()) {
            self.disabled_instruction_labels.remove(&label);
        }
        self.notify_composer(cx);
    }

    pub fn toggle_context_skills_action(&mut self, cx: &mut Context<Self>) {
        self.context_include_skills = !self.context_include_skills;
        self.notify_composer(cx);
    }

    pub fn toggle_context_memories_action(&mut self, cx: &mut Context<Self>) {
        self.context_include_memories = !self.context_include_memories;
        self.notify_composer(cx);
    }

    pub(crate) fn compute_context_xray_breakdown(
        &self,
        cx: &mut Context<Self>,
    ) -> pi_agent_core::PromptContextBreakdown {
        use std::hash::{Hash, Hasher};
        let ws = self.active_workspace_dir();
        let mut active_paths: Vec<PathBuf> = self
            .active_draft_files()
            .iter()
            .map(|f| ws.join(f))
            .collect();
        if let Some(ide_file) = self
            .ide_context
            .as_ref()
            .and_then(|c| c.active_file.as_deref())
        {
            active_paths.push(PathBuf::from(ide_file));
        }
        let paths_sig = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            ws.hash(&mut h);
            for p in &active_paths {
                p.hash(&mut h);
            }
            h.finish()
        };

        let instrs = {
            let now = std::time::Instant::now();
            let mut cache = self.context_instructions_cache.borrow_mut();
            let fresh = cache.as_ref().is_some_and(|(cws, csig, ts, _)| {
                cws == &ws
                    && *csig == paths_sig
                    && now.duration_since(*ts) < std::time::Duration::from_secs(10)
            });
            if fresh {
                cache.as_ref().unwrap().3.clone()
            } else {
                let placeholder = cache
                    .as_ref()
                    .filter(|(cws, _, _, _)| cws == &ws)
                    .map(|(_, _, _, list)| list.clone())
                    .unwrap_or_default();
                *cache = Some((ws.clone(), paths_sig, now, placeholder.clone()));
                drop(cache);
                let ws_bg = ws.clone();
                let ws_done = ws.clone();
                let active_bg = active_paths.clone();
                cx.spawn(async move |this, cx| {
                    let loaded = cx
                        .background_executor()
                        .spawn(async move {
                            pi_agent_core::discover_instructions_for_paths(
                                &ws_bg,
                                pi_agent_core::workspace_context::user_home_dir().as_deref(),
                                &active_bg,
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        let changed = {
                            let cache = this.context_instructions_cache.borrow();
                            cache.as_ref().is_none_or(|(cws, csig, _, prev)| {
                                cws != &ws_done
                                    || *csig != paths_sig
                                    || prev.len() != loaded.len()
                                    || prev
                                        .iter()
                                        .zip(loaded.iter())
                                        .any(|(a, b)| {
                                            a.label != b.label
                                                || a.estimated_tokens != b.estimated_tokens
                                        })
                            })
                        };
                        *this.context_instructions_cache.borrow_mut() = Some((
                            ws_done,
                            paths_sig,
                            std::time::Instant::now(),
                            loaded,
                        ));
                        *this.context_xray_cache.borrow_mut() = None;
                        if changed {
                            this.notify_composer(cx);
                        }
                    });
                })
                .detach();
                placeholder
            }
        };

        let xray_sig = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            paths_sig.hash(&mut h);
            instrs.len().hash(&mut h);
            for ins in &instrs {
                ins.label.hash(&mut h);
                ins.estimated_tokens.hash(&mut h);
            }
            let mut disabled_acc = 0u64;
            for lbl in &self.disabled_instruction_labels {
                let mut lh = std::collections::hash_map::DefaultHasher::new();
                lbl.hash(&mut lh);
                disabled_acc = disabled_acc.wrapping_add(lh.finish().rotate_left(9) ^ 0x517cc1b727220a95);
            }
            disabled_acc.hash(&mut h);
            self.session.id.hash(&mut h);
            self.session.messages.len().hash(&mut h);
            if let Some(last) = self.session.messages.last() {
                last.id.hash(&mut h);
                last.content.len().hash(&mut h);
            }
            self.context_include_skills.hash(&mut h);
            self.agent.skills.skills().len().hash(&mut h);
            self.agent.disabled_skills.len().hash(&mut h);
            self.preferences.use_local_memories.hash(&mut h);
            self.context_include_memories.hash(&mut h);
            self.local_memories.len().hash(&mut h);
            self.ide_context_attached.hash(&mut h);
            self.ide_context.as_ref().map(|c| c.updated_at).hash(&mut h);
            self.agent.tools.iter_tools().len().hash(&mut h);
            self.preferences.mcp_deferred_loading.hash(&mut h);
            h.finish()
        };

        if let Some((csig, cached)) = self.context_xray_cache.borrow().as_ref() {
            if *csig == xray_sig {
                return cached.clone();
            }
        }

        let skills_tokens = if self.context_include_skills {
            pi_agent_core::estimate_tokens(
                &self
                    .agent
                    .skills
                    .build_system_prompt_appendix_filtered(&self.agent.disabled_skills),
            )
        } else {
            0
        };
        let memories_tokens = if self.preferences.use_local_memories && self.context_include_memories {
            let ws_key = ws.display().to_string();
            pi_agent_core::estimate_tokens(&pi_agent_core::format_memories_appendix(
                &self.local_memories,
                &ws_key,
                4000,
            ))
        } else {
            0
        };
        let ide_tokens = if self.ide_context_attached {
            self.ide_context
                .as_ref()
                .and_then(|ctx| pi_agent_core::format_ide_context_prompt(ctx, &ws))
                .map(|s| pi_agent_core::estimate_tokens(&s))
                .unwrap_or(0)
        } else {
            0
        };
        let full_tools_tokens =
            pi_agent_core::estimate_tokens(&self.agent.tools.to_schema_json().to_string());
        let deferred_preview = self.mcp_manager.deferred_stats_preview(
            self.preferences
                .mcp_deferred_loading
                .then_some(pi_agent_core::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD),
        );
        let tools_tokens = full_tools_tokens.saturating_sub(deferred_preview.estimated_tokens_saved);
        let history_tokens: usize = self
            .session
            .messages
            .iter()
            .map(|m| pi_agent_core::estimate_tokens(&m.content))
            .sum();
        let breakdown = pi_agent_core::build_prompt_context_breakdown(
            350,
            &instrs,
            &self.disabled_instruction_labels,
            skills_tokens,
            memories_tokens,
            ide_tokens,
            tools_tokens,
            history_tokens,
        );
        *self.context_xray_cache.borrow_mut() = Some((xray_sig, breakdown.clone()));
        breakdown
    }

    pub fn ensure_native_helper_poller(&mut self, cx: &mut Context<Self>) {
        if self.native_helper_poller.is_some() {
            return;
        }
        self.native_helper_poller = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(220))
                .await;
            let keep = this
                .update_in(cx, |this, window, cx| {
                    let wv_events = this.native_webview.drain_events();
                    let tray_events = this.native_tray.drain_events();
                    let mut changed = false;
                    for ev in wv_events {
                        changed = true;
                        match ev {
                            crate::native_webview::WebViewEvent::ElementPicked {
                                selector,
                                tag,
                                text,
                                rect,
                                note,
                            } => {
                                let existing = this.input_state.read(cx).value().to_string();
                                let line = format!(
                                    "[WebView Element `{selector}` <{tag}> ({rect})] {}{}",
                                    text.trim(),
                                    if note.trim().is_empty() {
                                        String::new()
                                    } else {
                                        format!(" — Note: {}", note.trim())
                                    }
                                );
                                let composed = if existing.trim().is_empty() {
                                    line
                                } else {
                                    format!("{}\n{}", existing.trim_end(), line)
                                };
                                this.input_state.update(cx, |inp, cx| {
                                    inp.replace_all(composed.clone(), window, cx);
                                    let end = composed.len();
                                    inp.set_selected_range(end..end, cx);
                                });
                            }
                            crate::native_webview::WebViewEvent::ConsoleError { message } => {
                                this.browser_cdp_notice = format!("Console Error: {message}");
                            }
                            crate::native_webview::WebViewEvent::NetworkError { url, status } => {
                                this.browser_cdp_notice = format!("HTTP {status}: {url}");
                            }
                            crate::native_webview::WebViewEvent::Navigated { url } => {
                                this.preview_url_input
                                    .update(cx, |inp, cx| inp.set_value(url, window, cx));
                            }
                            crate::native_webview::WebViewEvent::Closed => {}
                        }
                    }
                    for ev in tray_events {
                        changed = true;
                        match ev {
                            crate::native_tray::TrayMenuEvent::ShowMainWindow => {
                                window.activate_window();
                            }
                            crate::native_tray::TrayMenuEvent::OpenQuickAsk => {
                                let app_weak = cx.entity().downgrade();
                                let lang = this.language;
                                crate::popout_window::open_quick_ask_window(app_weak, lang, cx);
                            }
                            crate::native_tray::TrayMenuEvent::OpenApprovals => {
                                window.activate_window();
                            }
                            crate::native_tray::TrayMenuEvent::ToggleVoice => {
                                window.activate_window();
                                this.toggle_voice_input(window, cx);
                            }
                            crate::native_tray::TrayMenuEvent::Quit => {
                                cx.quit();
                            }
                        }
                    }
                    if changed {
                        cx.notify();
                    }
                    let alive = this.native_webview.is_open() || this.native_tray.is_running();
                    if !alive {
                        this.native_helper_poller = None;
                    }
                    alive
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        }));
    }

    pub fn toggle_native_webview_action(&mut self, cx: &mut Context<Self>) {
        if self.native_webview.is_open() {
            self.native_webview.close();
            self.browser_cdp_notice = self
                .tr("已关闭原生 WebView", "Closed Native WebView")
                .into();
            cx.notify();
            return;
        }
        let raw_url = self.preview_url_input.read(cx).value().trim().to_string();
        let url = if raw_url.is_empty() {
            "http://127.0.0.1:3000".to_string()
        } else {
            raw_url
        };
        let annotate = self.preview_mode == PreviewInteractionMode::Annotate;
        let wv = self.native_webview.clone();
        self.browser_cdp_notice = self
            .tr("正在启动原生 WebView...", "Launching Native WebView...")
            .into();
        let task = self
            .runtime
            .spawn_blocking(move || wv.open_or_navigate(&url, annotate));
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.browser_cdp_notice = this
                            .tr("原生 WebView 已就绪", "Native WebView ready")
                            .into();
                        this.ensure_native_helper_poller(cx);
                    }
                    Ok(Err(err)) => this.browser_cdp_notice = err.to_string(),
                    Err(err) => this.browser_cdp_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_native_tray_action(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.preferences.native_tray_enabled = enabled;
        self.schedule_save(cx);
        if !enabled {
            self.native_tray.stop();
            cx.notify();
            return;
        }
        let tray = self.native_tray.clone();
        let running = self.active_runs.len();
        let approvals = self
            .active_runs
            .values()
            .filter(|r| r.pending_approval.is_some())
            .count();
        let task = self.runtime.spawn_blocking(move || {
            tray.start()?;
            tray.update_status(running, approvals);
            Ok::<_, anyhow::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => this.ensure_native_helper_poller(cx),
                    Ok(Err(err)) => this.run_error = Some(err.to_string()),
                    Err(err) => this.run_error = Some(err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_git_blame_action(&mut self, cx: &mut Context<Self>) {
        self.blame_visible = !self.blame_visible;
        if !self.blame_visible {
            self.blame_lines.clear();
            cx.notify();
            return;
        }
        let Some(rel_path) = self.review.selected.clone() else {
            self.blame_visible = false;
            cx.notify();
            return;
        };
        let ws = self.active_workspace_dir();
        let task = self
            .runtime
            .spawn(async move { review::git_blame_file(&ws, &rel_path, 300).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok(lines)) = res {
                    this.blame_lines = lines;
                } else {
                    this.blame_lines.clear();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn select_git_history_subtab(&mut self, tab: u8, cx: &mut Context<Self>) {
        self.git_history_subtab = tab;
        let ws = self.active_workspace_dir();
        if tab == 1 {
            let task = self
                .runtime
                .spawn(async move { review::git_commit_graph(&ws, 40).await });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(entries)) = task.await {
                    let _ = this.update(cx, |this, cx| {
                        this.git_graph_entries = entries;
                        cx.notify();
                    });
                }
            })
            .detach();
        } else if tab == 2 {
            let task = self
                .runtime
                .spawn(async move { review::git_reflog(&ws, 30).await });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(entries)) = task.await {
                    let _ = this.update(cx, |this, cx| {
                        this.git_reflog_entries = entries;
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        cx.notify();
    }

    pub fn restore_reflog_entry_action(&mut self, hash: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let task = self
            .runtime
            .spawn(async move { review::git_reset_to_ref(&ws, &hash, true).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        this.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_action_notice = err.to_string(),
                    Err(err) => this.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_skill_eval_target_action(&mut self, skill_id: String, cx: &mut Context<Self>) {
        self.skill_eval_target_id = skill_id;
        self.skill_eval_report = None;
        cx.notify();
    }

    pub fn run_skill_trigger_eval_action(&mut self, cx: &mut Context<Self>) {
        let target_id = self.skill_eval_target_id.clone();
        let Some(target) = self
            .agent
            .skills
            .all()
            .iter()
            .find(|s| s.id == target_id)
            .cloned()
        else {
            self.skill_status_notice = self
                .tr("未找到选中的 Skill", "Selected skill not found")
                .into();
            cx.notify();
            return;
        };
        let raw = self.skill_eval_input.read(cx).value().to_string();
        let mut cases = pi_agent_core::parse_skill_eval_cases(&raw);
        if cases.is_empty() {
            cases.push(pi_agent_core::SkillEvalCase {
                prompt: format!("{} {}", target.name_en, target.description_en),
                expect_triggered: true,
            });
            cases.push(pi_agent_core::SkillEvalCase {
                prompt: "unrelated arithmetic calculation 2+2".into(),
                expect_triggered: false,
            });
        }
        let report =
            pi_agent_core::evaluate_skill_triggers(&target, self.agent.skills.all(), &cases);
        self.skill_eval_report = Some(report);
        cx.notify();
    }

    pub fn run_skill_ab_eval_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let target_id = self.skill_eval_target_id.clone();
        let Some(target) = self
            .agent
            .skills
            .all()
            .iter()
            .find(|s| s.id == target_id)
            .cloned()
        else {
            return;
        };
        let sample = self
            .skill_eval_input
            .read(cx)
            .value()
            .lines()
            .find_map(|l| {
                let t = l.trim().trim_start_matches('+').trim();
                (!t.is_empty() && !t.starts_with('-')).then(|| t.to_string())
            })
            .unwrap_or_else(|| target.description_en.clone());
        let prompt = pi_agent_core::build_skill_ab_eval_prompt(&target, &sample);
        self.show_settings = false;
        self.selected_nav = "chat";
        self.submit_prompt(prompt, cx);
    }

    pub fn refresh_whisper_status_action(&mut self, cx: &mut Context<Self>) {
        let cfg = self.effective_voice_config();
        self.whisper_status = crate::voice_input::detect_whisper_cli(&cfg.binary_path);
        cx.notify();
    }

    pub fn install_whisper_cli_brew_action(&mut self, cx: &mut Context<Self>) {
        let cfg = self.effective_voice_config();
        self.voice_notice = self
            .tr(
                "正在运行 `brew install whisper-cpp`...",
                "Running `brew install whisper-cpp`...",
            )
            .into();
        let task = self.runtime.spawn(async move {
            let out = tokio::process::Command::new("brew")
                .args(["install", "whisper-cpp"])
                .output()
                .await?;
            let status = crate::voice_input::detect_whisper_cli(&cfg.binary_path);
            if !out.status.success() {
                anyhow::bail!(
                    "brew install failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            Ok::<_, anyhow::Error>(status)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(status)) => {
                        this.whisper_status = status;
                        this.voice_notice = this
                            .tr("whisper-cpp 安装完成", "whisper-cpp installed cleanly")
                            .into();
                    }
                    Ok(Err(err)) => this.voice_notice = err.to_string(),
                    Err(err) => this.voice_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn transcribe_audio_file_action(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.audio_transcribing {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.tr(
                    "选择要离线转写的音频文件 (.wav/.m4a/.mp3/.ogg/.flac)",
                    "Select an audio file to transcribe offline (.wav/.m4a/.mp3/.ogg/.flac)",
                )
                .into(),
            ),
        });
        let cfg = self.effective_voice_config();
        let rt = self.runtime.handle().clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(audio_path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.audio_transcribing = true;
                this.voice_notice = format!("Transcribing {}...", audio_path.display());
                cx.notify();
            });
            let fname = audio_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("audio")
                .to_string();
            let res = rt
                .spawn_blocking(move || crate::voice_input::transcribe_audio_file(&cfg, &audio_path))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.audio_transcribing = false;
                match res {
                    Ok(Ok(text)) if !text.trim().is_empty() => {
                        let block = format!("[Audio Transcript: {fname}]\n{}", text.trim());
                        let existing = this.input_state.read(cx).value().to_string();
                        let composed = crate::voice_input::compose_transcript(&existing, &block);
                        this.input_state.update(cx, |inp, cx| {
                            inp.replace_all(composed.clone(), window, cx);
                            let end = composed.len();
                            inp.set_selected_range(end..end, cx);
                        });
                        this.voice_notice = format!("Transcribed {fname}");
                    }
                    Ok(Ok(_)) => {
                        this.voice_notice = this
                            .tr("未识别到有效语音内容", "No speech recognized in audio file")
                            .into();
                    }
                    Ok(Err(err)) => {
                        this.voice_notice = err.to_string();
                    }
                    Err(err) => {
                        this.voice_notice = err.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

pub(crate) fn swap_active_session(
    active: &mut Session,
    history: &mut HashMap<String, Session>,
    summaries: &mut HashMap<String, desktop_state::SessionSummary>,
    target_id: &str,
) -> bool {
    if active.id == target_id {
        return true;
    }
    let Some(next) = history.remove(target_id) else {
        return false;
    };
    let prev = std::mem::replace(active, next);
    let prev_id = prev.id.clone();
    summaries.insert(
        prev_id.clone(),
        desktop_state::SessionSummary::from_session(&prev),
    );
    history.insert(prev_id, prev);
    true
}

#[cfg(test)]
mod tests {
    use super::{push_nav_history, swap_active_session};

    #[test]
    fn nav_history_deduplicates_consecutive_ids_and_caps_at_fifty() {
        let mut stack = Vec::new();
        push_nav_history(&mut stack, "s1");
        push_nav_history(&mut stack, "s1");
        assert_eq!(stack, vec!["s1"]);

        for i in 2..=60 {
            push_nav_history(&mut stack, &format!("s{i}"));
        }
        assert_eq!(stack.len(), 50);
        assert_eq!(stack.first().map(String::as_str), Some("s11"));
        assert_eq!(stack.last().map(String::as_str), Some("s60"));
    }

    #[test]
    fn batch_inbox_operations_mark_read_and_archive_only_eligible_items() {
        let mut items = vec![
            crate::desktop_state::AutomationInboxItem {
                id: "1".into(),
                automation_id: "a1".into(),
                automation_name: "Check".into(),
                session_id: "s1".into(),
                status: "completed".into(),
                summary: "ok".into(),
                created_at: 1,
                unread: true,
                archived: false,
                worktree_branch: None,
                worktree_path: None,
                base_branch: None,
            },
            crate::desktop_state::AutomationInboxItem {
                id: "2".into(),
                automation_id: "a2".into(),
                automation_name: "Lint".into(),
                session_id: "s2".into(),
                status: "completed".into(),
                summary: "clean".into(),
                created_at: 2,
                unread: false,
                archived: false,
                worktree_branch: None,
                worktree_path: None,
                base_branch: None,
            },
        ];
        assert_eq!(super::archive_read_inbox_items_vec(&mut items), 1);
        assert!(items[1].archived);
        assert!(!items[0].archived);
        assert_eq!(super::mark_all_inbox_items_read(&mut items), 1);
        assert!(!items[0].unread);
    }

    #[test]
    fn thread_find_matching_ids_searches_content_reasoning_and_tools() {
        let mut m1 = pi_agent_core::Message::user("Check Cargo.toml dependencies");
        m1.id = "m1".into();
        let mut m2 = pi_agent_core::Message::assistant("Done");
        m2.id = "m2".into();
        m2.reasoning = Some("Inspecting workspace".into());
        m2.tool_result = Some(pi_agent_core::ToolResult {
            tool_call_id: "c1".into(),
            name: "grep".into(),
            output: "Found cargo lock".into(),
            is_error: false,
            images: Vec::new(),
        });
        let messages = vec![m1, m2];
        assert_eq!(
            super::thread_find_matching_ids(&messages, "cargo"),
            vec!["m1".to_string(), "m2".to_string()]
        );
        assert_eq!(
            super::thread_find_matching_ids(&messages, "workspace"),
            vec!["m2".to_string()]
        );
        assert!(super::thread_find_matching_ids(&messages, "   ").is_empty());
    }

    #[test]
    fn zero_copy_swap_active_session_preserves_both_sessions() {
        let mut active = pi_agent_core::Session::new("s1", "First");
        active
            .messages
            .push(pi_agent_core::Message::user("hello s1"));
        let mut target = pi_agent_core::Session::new("s2", "Second");
        target
            .messages
            .push(pi_agent_core::Message::user("hello s2"));
        let mut history = std::collections::HashMap::new();
        history.insert(target.id.clone(), target);
        let mut summaries = std::collections::HashMap::new();

        assert!(swap_active_session(
            &mut active,
            &mut history,
            &mut summaries,
            "s2"
        ));
        assert_eq!(active.id, "s2");
        assert_eq!(active.messages.len(), 1);
        assert_eq!(active.messages[0].content, "hello s2");
        assert!(!history.contains_key("s2"));
        assert_eq!(history.get("s1").map(|s| s.messages.len()), Some(1));
        assert_eq!(
            summaries.get("s1").map(|sum| sum.message_count),
            Some(1)
        );
    }
}
