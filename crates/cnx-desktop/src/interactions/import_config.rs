use super::*;

impl PiDesktopApp {
    pub fn receive_agentconfig_url(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.show_settings = true;
        self.settings_ui.settings_section = settings::Section::AgentConfig;
        self.settings_ui
            .settings_expanded_cards
            .insert("advanced-sync");
        match agentconfig_sources::subscription_source(url) {
            Ok(Some(source)) => self.fetch_agentconfig_source(source, window, cx),
            Ok(None) => {
                self.stage_agentconfig(agent_config::bundle_from_deep_link(url), window, cx)
            }
            Err(error) => self.stage_agentconfig(Err(error), window, cx),
        }
        if self.agentconfig.agentconfig_pending_preview.is_some() {
            self.agentconfig
                .agentconfig_url_input
                .update(cx, |input, cx| input.clean(window, cx));
        }
        window.activate_window();
        cx.activate(true);
    }

    pub fn import_agentconfig_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self
            .agentconfig
            .agentconfig_url_input
            .read(cx)
            .value()
            .to_string();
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
        self.agentconfig.agentconfig_fetch_generation = self
            .agentconfig
            .agentconfig_fetch_generation
            .wrapping_add(1);
        if let Some(worker) = self.agentconfig.agentconfig_fetch_abort.take() {
            worker.abort();
        }
        self.agentconfig.agentconfig_fetching = false;
        self.agentconfig.agentconfig_remove_target = None;
        self.agentconfig.agentconfig_pending_source = None;
        self.agentconfig.agentconfig_source_checked_at = None;
        self.agentconfig.agentconfig_pending_target = None;
        self.agentconfig.agentconfig_pending_original = None;
        self.agentconfig.agentconfig_pending_raw = None;
        self.agentconfig.agentconfig_pending_preview = None;
        self.agentconfig.agentconfig_resolved_import = None;
        self.agentconfig
            .agentconfig_password_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig
            .agentconfig_backup_password_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig.agentconfig_backup_expanded = false;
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
                self.agentconfig
                    .agentconfig_model_select
                    .update(cx, |select, cx| {
                        select.set_items(models, window, cx);
                        select.set_selected_index(Some(IndexPath::new(0)), window, cx);
                    });
                self.agentconfig.agentconfig_pending_raw = Some(raw);
                let can_resolve = !preview.requires_password;
                self.agentconfig.agentconfig_pending_preview = Some(preview);
                self.agentconfig.agentconfig_status.clear();
                if can_resolve {
                    self.preview_agentconfig(cx);
                }
            }
            Err(_) => {
                self.agentconfig.agentconfig_status = self.tr(
                    "配置无效，请检查链接或文件的格式、版本与完整性。",
                    "Invalid configuration. Check the link or file format, version and completeness.",
                ).into();
            }
        }
        cx.notify();
    }

    pub fn cancel_agentconfig(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agentconfig.agentconfig_fetch_generation = self
            .agentconfig
            .agentconfig_fetch_generation
            .wrapping_add(1);
        if let Some(worker) = self.agentconfig.agentconfig_fetch_abort.take() {
            worker.abort();
        }
        self.agentconfig.agentconfig_fetching = false;
        self.agentconfig.agentconfig_remove_target = None;
        self.agentconfig.agentconfig_pending_source = None;
        self.agentconfig.agentconfig_source_checked_at = None;
        self.agentconfig.agentconfig_pending_target = None;
        self.agentconfig.agentconfig_pending_original = None;
        self.agentconfig.agentconfig_pending_raw = None;
        self.agentconfig.agentconfig_pending_preview = None;
        self.agentconfig.agentconfig_resolved_import = None;
        self.agentconfig
            .agentconfig_password_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig
            .agentconfig_url_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig.agentconfig_status.clear();
        cx.notify();
    }

    pub fn copy_agentconfig_link(&mut self, cx: &mut Context<Self>) {
        let config = ModelConfig {
            provider: "openai-compatible".into(),
            model: self.model_identifier.clone(),
            api_base: Some(self.api_base.clone()),
            api_key: (!self.api_key.trim().is_empty()).then_some(self.api_key.clone()),
            ..ModelConfig::default()
        };
        let options = ExportOptions {
            trust: TrustMode::Self_,
            include_credentials: true,
            password: None,
            ..ExportOptions::default()
        };
        match agent_config::export_bundle(&config, &[], options) {
            Ok((_, link)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(link));
                self.agentconfig.agentconfig_utility_status = self
                    .tr(
                        "分享链接已复制（含 API Key，请勿公开分享）",
                        "Shared link copied with API key (do not share publicly)",
                    )
                    .into();
            }
            Err(error) => {
                self.agentconfig.agentconfig_utility_status =
                    format!("{}: {error}", self.tr("分享失败", "Sharing failed"));
            }
        }
        cx.notify();
    }

    pub fn copy_ccswitch_link(&mut self, cx: &mut Context<Self>) {
        let creds = CredentialStore::new(CredentialStore::default_path());
        let env_fallback = self.legacy_fallback.as_ref();
        let target = self
            .provider_ui
            .provider_registry
            .resolve_active_target(&creds, env_fallback);
        let wire_api = target
            .as_ref()
            .map(|target| target.wire_api)
            .unwrap_or(cnx_runtime::provider_registry::WireApi::Responses);
        let name = target
            .as_ref()
            .map(|target| target.source_label.trim())
            .filter(|label| !label.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.identity.brand_name.trim().to_string());
        let provider = cnx_runtime::ccswitch::CcswitchCodexProvider {
            name,
            base_url: self.api_base.trim().to_string(),
            wire_api,
            api_key: self.api_key.trim().to_string(),
            models: if self.model_identifier.trim().is_empty() {
                Vec::new()
            } else {
                vec![self.model_identifier.trim().to_string()]
            },
            activate: true,
            warnings: Vec::new(),
        };
        match cnx_runtime::ccswitch::build_ccswitch_codex_link(&provider) {
            Ok(link) => {
                cx.write_to_clipboard(ClipboardItem::new_string(link));
                self.agentconfig.agentconfig_utility_status = self
                    .tr(
                        "CC Switch 链接已复制（含 API Key，请勿公开分享）",
                        "CC Switch link copied with API key (do not share publicly)",
                    )
                    .into();
            }
            Err(error) => {
                self.agentconfig.agentconfig_utility_status =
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
                this.agentconfig.agentconfig_utility_status = match registration {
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
        self.agentconfig.agentconfig_fetching = true;
        let generation = self.agentconfig.agentconfig_fetch_generation;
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
                if generation != this.agentconfig.agentconfig_fetch_generation {
                    return;
                }
                this.agentconfig.agentconfig_fetching = false;
                match result {
                    Ok(Some(raw)) => this.stage_agentconfig(Ok(raw), window, cx),
                    Ok(None) => {}
                    Err(_) => {
                        this.agentconfig.agentconfig_status = this.tr(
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
        self.agentconfig.agentconfig_resolved_import = None;
        let Some(raw) = self.agentconfig.agentconfig_pending_raw.clone() else {
            self.agentconfig.agentconfig_status = self
                .tr(
                    "请先导入 AgentConfig 链接或文件。",
                    "Import an AgentConfig link or file first.",
                )
                .into();
            cx.notify();
            return;
        };
        let password = self
            .agentconfig
            .agentconfig_password_input
            .read(cx)
            .unmask_value()
            .to_string();
        let password = (!password.trim().is_empty()).then_some(password.as_str());
        let selected_index = self
            .agentconfig
            .agentconfig_model_select
            .read(cx)
            .selected_index(cx)
            .and_then(|index| index.row.checked_sub(1));
        let imported = match agentconfig_links::resolve_import(&raw, password, selected_index) {
            Ok(imported) => imported,
            Err(error) => {
                self.agentconfig.agentconfig_status = match error {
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
        self.agentconfig.agentconfig_resolved_import = Some(imported);
        self.agentconfig.agentconfig_status.clear();
        cx.notify();
    }

    pub fn apply_agentconfig(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.settings_saved = false;
        let Some(imported) = self.agentconfig.agentconfig_resolved_import.clone() else {
            self.agentconfig.agentconfig_status = self
                .tr(
                    "请先解密并预览变更。",
                    "Preview the resolved changes first.",
                )
                .into();
            cx.notify();
            return;
        };
        if self.persistence.storage_read_failed {
            self.agentconfig.agentconfig_status = self
                .tr(
                    "本地配置无法读取，导入已停止以保护已有数据。",
                    "Local storage could not be read. Import stopped to protect existing data.",
                )
                .into();
            cx.notify();
            return;
        }
        if let Err(error) = self.save_agentconfig_bundle(imported.model_config.as_ref()) {
            self.agentconfig.agentconfig_status = error.to_string();
            cx.notify();
            return;
        }
        if let Some(config) = imported.model_config {
            self.activate_agentconfig_model(config, window, cx);
        }
        self.agentconfig.agentconfig_pending_raw = None;
        self.agentconfig.agentconfig_pending_preview = None;
        self.agentconfig.agentconfig_resolved_import = None;
        self.agentconfig.agentconfig_pending_source = None;
        self.agentconfig.agentconfig_source_checked_at = None;
        self.agentconfig.agentconfig_pending_target = None;
        self.agentconfig.agentconfig_pending_original = None;
        self.agentconfig
            .agentconfig_password_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig
            .agentconfig_url_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.agentconfig.agentconfig_status = self
            .tr("配置包已导入。", "Configuration bundle imported.")
            .into();
        self.settings_ui.settings_saved = true;
        cx.notify();
    }

    pub(super) fn activate_agentconfig_model(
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
        let (ch_id, _) = self.provider_ui.provider_registry.upsert_channel(
            cnx_runtime::provider_registry::ChannelProfile {
                id: String::new(),
                name: format!("AgentConfig ({})", self.model_identifier),
                base_url: self.api_base.clone(),
                wire_api: if uses_responses {
                    cnx_runtime::provider_registry::WireApi::Responses
                } else {
                    cnx_runtime::provider_registry::WireApi::ChatCompletions
                },
                enabled: true,
                source: cnx_runtime::provider_registry::ChannelSource::AgentConfig,
                created_at: desktop_state::now(),
            },
            &[(
                self.model_identifier.as_str(),
                self.model_identifier.as_str(),
            )],
        );
        if !self.api_key.trim().is_empty() {
            let store = CredentialStore::new(CredentialStore::default_path());
            let _ = store.save_channel_key(
                &ch_id,
                cnx_runtime::auth::StoredApiKey {
                    api_key: self.api_key.clone(),
                    api_base: (!self.api_base.trim().is_empty()).then(|| self.api_base.clone()),
                },
            );
        }
        let key = cnx_runtime::provider_registry::model_key_for(
            &cnx_runtime::provider_registry::ModelSource::Channel { channel_id: ch_id },
            &self.model_identifier,
        );
        self.provider_ui
            .provider_registry
            .set_active_model_by_key(&key);
        self.save_provider_registry();
        self.settings_ui
            .settings_base_input
            .update(cx, |input, cx| {
                input.set_value(self.api_base.clone(), window, cx)
            });
        self.settings_ui
            .settings_model_input
            .update(cx, |input, cx| {
                input.set_value(self.model_identifier.clone(), window, cx)
            });
        self.settings_ui
            .settings_key_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.preferences.api_base = Some(self.api_base.clone());
        self.preferences.allow_environment_credentials = false;
        self.legacy_fallback = None;
        self.preferences.model = self.model_identifier.clone();
    }

    pub fn export_agentconfig(
        &mut self,
        include_credentials: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let password = self
            .agentconfig
            .agentconfig_backup_password_input
            .read(cx)
            .unmask_value()
            .to_string();
        let config = ModelConfig {
            provider: "openai-compatible".into(),
            model: self.model_identifier.clone(),
            api_base: Some(self.api_base.clone()),
            api_key: (!self.api_key.trim().is_empty()).then_some(self.api_key.clone()),
            temperature: 0.2,
            max_tokens: Some(8192),
        };
        let backup_password = (!password.trim().is_empty()).then_some(password);
        let options = ExportOptions {
            label: Some(format!("{} setup", self.identity.brand_name)),
            trust: if include_credentials {
                TrustMode::Self_
            } else {
                TrustMode::Shared
            },
            password: if include_credentials {
                backup_password
            } else {
                None
            },
            include_credentials,
        };
        let (raw, _deep_link) =
            match agent_config::export_bundle(&config, self.skill_registry.skills(), options) {
                Ok(bundle) => bundle,
                Err(error) => {
                    self.agentconfig.agentconfig_utility_status =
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
                            this.agentconfig.agentconfig_utility_status =
                                format!("{}: {}", this.tr("已导出", "Exported"), path.display());
                        }
                        Err(error) => {
                            this.agentconfig.agentconfig_utility_status =
                                format!("{}: {error}", this.tr("导出失败", "Export failed"));
                        }
                    },
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.agentconfig.agentconfig_utility_status =
                            format!("{}: {error}", this.tr("导出失败", "Export failed"));
                    }
                    Err(error) => {
                        this.agentconfig.agentconfig_utility_status =
                            format!("{}: {error}", this.tr("导出失败", "Export failed"));
                    }
                }
                if include_credentials {
                    this.agentconfig
                        .agentconfig_backup_password_input
                        .update(cx, |input, cx| input.clean(window, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn import_codex_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_executing {
            self.settings_ui.settings_error = self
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
                        let raw =
                            crate::execution::read_file_utf8_bounded(&path, 32 * 1024 * 1024)?;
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
                    this.settings_ui.settings_error =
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
                self.settings_ui.settings_error =
                    format!("{}: {error}", self.tr("导出失败", "Export failed"));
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
                            this.settings_ui.settings_error = format!(
                                "{}: {}",
                                this.tr("会话已导出", "Session exported"),
                                path.display()
                            );
                        }
                        Err(error) => {
                            this.settings_ui.settings_error =
                                format!("{}: {error}", this.tr("导出失败", "Export failed"));
                        }
                    },
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.settings_ui.settings_error =
                            format!("{}: {error}", this.tr("导出失败", "Export failed"));
                    }
                    Err(error) => {
                        this.settings_ui.settings_error =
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
        self.codex_import.codex_import_candidate = None;
        self.native_ui.show_onboard_banner = false;
        self.persist_active_session();
        self.scroll_ui.root_focus.focus(window, cx);
        cx.notify();
    }

    pub fn import_codex_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bundle = match cnx_runtime::codex_config::discover_all_default() {
            Ok(Some(bundle)) => bundle,
            Ok(None) => {
                let message: String = self
                    .tr(
                        "未在 ~/.codex 找到可导入的渠道、API Key 或账户。",
                        "No importable providers, API keys, or accounts found in ~/.codex.",
                    )
                    .into();
                self.settings_ui.settings_error = message.clone();
                self.settings_ui.settings_saved = false;
                if !self.settings_ui.show_settings {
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
                self.settings_ui.settings_error = message.clone();
                self.settings_ui.settings_saved = false;
                if !self.settings_ui.show_settings {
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
        let import_summary = match self
            .provider_ui
            .provider_registry
            .import_codex_bundle(&bundle, &store)
        {
            Ok(summary) => summary,
            Err(error) => {
                self.settings_ui.settings_error = format!(
                    "{}: {error:#}",
                    self.tr("保存 Codex 凭据失败", "Could not save Codex credentials")
                );
                cx.notify();
                return;
            }
        };
        let _ = self
            .provider_ui
            .provider_registry_store
            .save(&self.provider_ui.provider_registry);
        self.sync_active_target_to_fields(window, cx);
        let probe_channel_id = self
            .provider_ui
            .provider_registry
            .active_model()
            .and_then(|m| match &m.source {
                cnx_runtime::provider_registry::ModelSource::Channel { channel_id } => {
                    Some(channel_id.clone())
                }
                _ => None,
            })
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .channels
                    .iter()
                    .find(|c| c.enabled && !c.base_url.contains("YOUR-RESOURCE"))
                    .map(|c| c.id.clone())
            })
            .filter(|cid| {
                self.provider_ui
                    .provider_registry
                    .channels
                    .iter()
                    .find(|c| c.id == *cid)
                    .is_some_and(|c| !c.base_url.contains("YOUR-RESOURCE"))
                    && store
                        .get_channel_key(cid)
                        .ok()
                        .flatten()
                        .is_some_and(|k| !k.api_key.trim().is_empty())
            });
        if let Some(cid) = probe_channel_id {
            self.fetch_channel_models(cid, true, window, cx);
        }

        let shell_env = cnx_runtime::load_shell_environment_policy(&bundle.source_dir);
        if !shell_env.is_default() {
            self.preferences.managed_shell_env_policy = Some(shell_env.clone());
            self.codex_eco.codex_shell_env_policy = shell_env;
            self.codex_eco.codex_shell_env_from_managed = true;
        }
        let catalog = cnx_runtime::load_model_catalog(&bundle.source_dir);
        if !catalog.is_empty() {
            let context_overrides: Vec<(String, usize)> = catalog
                .iter()
                .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
                .collect();
            if !context_overrides.is_empty() {
                cnx_runtime::compact::register_model_context_windows(&context_overrides);
            }
            self.preferences.managed_model_catalog = catalog.clone();
            self.codex_eco.codex_model_catalog = catalog;
            self.codex_eco.codex_model_catalog_from_managed = true;
        }

        self.preferences.allow_environment_credentials = false;
        self.legacy_fallback = None;
        self.preferences.codex_import_prompt_dismissed = true;
        self.codex_import.codex_import_candidate = None;
        if self.has_active_model_credential() || !self.api_key.trim().is_empty() {
            self.native_ui.show_onboard_banner = false;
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
        self.settings_ui.settings_error.clear();
        self.settings_ui.settings_saved = true;
        window.push_notification(
            Notification::new()
                .id::<CodexConfigImportNotice>()
                .message(summary),
            cx,
        );
        cx.notify();
    }

    pub(super) fn activate_imported_session(
        &mut self,
        mut session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !session.engine.is_compiled() {
            session.set_engine(cnx_runtime::EngineKind::default());
        }
        session.initiator = cnx_protocol::SessionInitiator::Imported;
        session.initiator_label = None;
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
        self.scroll_ui.transcript_visible_limit = workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
        self.scroll_ui.transcript_window_anchor = None;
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
        self.scroll_ui.transcript_list = self.new_transcript_list(cx);
        self.scroll_ui.scroll_pinned = true;
        self.restore_task_state();
        self.input_state.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        self.settings_ui.settings_engine.update(cx, |state, cx| {
            state.set_selected_index(
                Some(IndexPath::new(settings::engine_index(self.session.engine))),
                window,
                cx,
            );
        });
        self.preferences.engine = self.session.engine;
        self.preferences.policy_profile =
            cnx_runtime::PolicyProfile::default_for_engine(self.session.engine);
        self.settings_ui.show_settings = false;
        self.sidebar.selected_nav = "chat";
        self.status_message = self
            .tr("Codex 会话已导入。", "Codex session imported.")
            .into();
        self.settings_ui.settings_error.clear();
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn open_codex_import_wizard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project_nav.project_menu_open = false;
        self.settings_ui.show_settings = true;
        self.settings_ui.settings_section = settings::Section::Providers;
        self.provider_ui.selected_node = settings::ProviderNavSelection::CodexSync;
        if self.codex_import.codex_import_discovery.is_none()
            && !self.codex_import.codex_import_scanning
        {
            self.scan_codex_home(None, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn scan_codex_home(
        &mut self,
        explicit_dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.codex_import.codex_import_scanning || self.codex_import.codex_import_running {
            return;
        }
        let target = explicit_dir.or_else(cnx_runtime::codex_import::default_codex_home);
        let Some(codex_home) = target else {
            self.codex_import.codex_import_error = self
                .tr(
                    "未找到默认的 ~/.codex 目录，请手动选择。",
                    "Could not locate ~/.codex automatically; please choose a folder.",
                )
                .into();
            cx.notify();
            return;
        };
        self.codex_import.codex_import_scanning = true;
        self.codex_import.codex_import_error.clear();
        self.codex_import.codex_import_status = format!(
            "{} {}...",
            self.tr("正在扫描", "Scanning"),
            codex_home.display()
        );
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    cnx_runtime::codex_import::discover_codex_home(&codex_home)
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.codex_import.codex_import_scanning = false;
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
                        this.codex_import.codex_import_selected_projects = selected;
                        this.codex_import.codex_import_status = match this.language {
                            Language::Chinese => format!(
                                "在 {} 中发现 {total_projects} 个项目、{total_threads} 条会话。",
                                discovery.codex_home.display()
                            ),
                            Language::English => format!(
                                "Found {total_projects} projects and {total_threads} sessions in {}.",
                                discovery.codex_home.display()
                            ),
                        };
                        this.codex_import.codex_import_error.clear();
                        this.codex_import.codex_import_discovery = Some(discovery);
                    }
                    Err(error) => {
                        this.codex_import.codex_import_status.clear();
                        this.codex_import.codex_import_error = format!(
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

    pub(crate) fn pick_codex_home_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.codex_import.codex_import_scanning || self.codex_import.codex_import_running {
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

    pub(crate) fn toggle_codex_import_project(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self
            .codex_import
            .codex_import_selected_projects
            .remove(&path)
        {
            self.codex_import
                .codex_import_selected_projects
                .insert(path);
        }
        cx.notify();
    }

    pub(crate) fn select_all_codex_import_projects(&mut self, cx: &mut Context<Self>) {
        if let Some(ref discovery) = self.codex_import.codex_import_discovery {
            self.codex_import.codex_import_selected_projects = discovery
                .projects
                .iter()
                .filter(|p| p.exists_on_disk)
                .map(|p| p.root_path.clone())
                .collect();
            cx.notify();
        }
    }

    pub(crate) fn clear_codex_import_projects(&mut self, cx: &mut Context<Self>) {
        self.codex_import.codex_import_selected_projects.clear();
        cx.notify();
    }

    pub(crate) fn close_codex_import_preview(&mut self, cx: &mut Context<Self>) {
        if self.codex_import.codex_import_running {
            return;
        }
        self.codex_import.codex_import_discovery = None;
        self.codex_import.codex_import_selected_projects.clear();
        self.codex_import.codex_import_error.clear();
        cx.notify();
    }

    pub(crate) fn relocate_codex_import_project(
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
                this.codex_import
                    .codex_import_selected_projects
                    .insert(old_root.clone());
                this.codex_import
                    .codex_import_relocations
                    .insert(old_root, picked);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn run_codex_bulk_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_executing
            || self.codex_import.codex_import_running
            || self.codex_import.codex_import_scanning
            || self.codex_import.codex_import_selected_projects.is_empty()
        {
            return;
        }
        let Some(discovery) = self.codex_import.codex_import_discovery.clone() else {
            return;
        };
        let selected = self.codex_import.codex_import_selected_projects.clone();
        let relocations = self.codex_import.codex_import_relocations.clone();
        let options = cnx_runtime::codex_import::CodexImportOptions {
            include_archived: self.codex_import.codex_import_include_archived,
            include_subagents: false,
            include_exec: self.codex_import.codex_import_include_exec,
            max_sessions_per_project: None,
            keep_raw_events: false,
        };
        let policy = if self.codex_import.codex_import_update_existing {
            codex_import::ConflictPolicy::UpdateIfNewer
        } else {
            codex_import::ConflictPolicy::SkipExisting
        };
        let current_workspace = self.workspace_dir.clone();
        let source_codex_home = discovery.codex_home.clone();

        self.codex_import.codex_import_running = true;
        self.codex_import.codex_import_error.clear();
        self.codex_import.codex_import_status = self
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
                this.codex_import.codex_import_running = false;
                let mut summary = outcome.summary;

                for alias in outcome.current_workspace_aliases {
                    let alias_key = cnx_runtime::codex_import::normalize_project_key(&alias);
                    let present = this.project_overrides.codex_source_roots.iter().any(|p| {
                        cnx_runtime::codex_import::normalize_project_key(std::path::Path::new(p))
                            == alias_key
                    });
                    if !present {
                        this.project_overrides
                            .codex_source_roots
                            .push(alias.to_string_lossy().into_owned());
                    }
                }

                if !outcome.current_workspace_sessions.is_empty() {
                    if this.persistence.storage_read_failed {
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

                this.codex_import.codex_import_status = match this.language {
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
                if this.codex_import.codex_import_full_migration {
                    let eco_summary = this.migrate_codex_ecosystem_from(source_codex_home, cx);
                    if !eco_summary.is_empty() {
                        this.codex_import.codex_import_status.push(' ');
                        this.codex_import.codex_import_status.push_str(&eco_summary);
                    }
                }
                if !summary.errors.is_empty() {
                    this.codex_import.codex_import_error = summary.errors.join(" | ");
                } else if !summary.warnings.is_empty() {
                    let count = summary.warnings.len();
                    let sample = summary.warnings.first().cloned().unwrap_or_default();
                    this.codex_import.codex_import_error = match this.language {
                        Language::Chinese => format!("{count} 条提示：{sample}"),
                        Language::English => format!("{count} notice(s): {sample}"),
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }
}
