use super::*;

impl PiDesktopApp {
    pub(crate) fn live_thread_snapshot(
        &self,
        session_id: &str,
    ) -> Option<(String, Vec<cnx_runtime::Message>, bool)> {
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
                self.review_ui.review_action_notice = err.to_string();
                cx.notify();
                return;
            }
        };
        let req_path = rel_path.clone();
        self.sync_remote.remote_file_preview_loading = true;
        self.ws_ops.selected_preview_file = Some(rel_path.clone());
        let worker = self
            .runtime
            .spawn(async move { client.read_file(&sid, &req_path).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.remote_file_preview_loading = false;
                match res {
                    Ok(Ok(text)) => {
                        this.ws_ops.selected_preview_file = Some(rel_path);
                        this.ws_ops.preview_file_content = text;
                        this.ws_ops.preview_line_start = None;
                        this.ws_ops.preview_line_end = None;
                        this.overlay_ui.right_panel_tab = RightPanelTab::Files;
                        this.review_ui.review_visible = true;
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn download_remote_preview_file_copy_action(
        &mut self,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        let clean = rel_path.trim().to_string();
        if clean.is_empty() {
            return;
        }
        let dest_dir = cnx_protocol::paths::user_home_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Downloads");
        let direct_cfg = self.effective_direct_remote().clone();
        if direct_cfg.enabled {
            let req_rel = clean.clone();
            let dest_clone = dest_dir.clone();
            let worker = self.runtime.spawn(async move {
                cnx_runtime::ssh_bridge::download_direct_remote_file(
                    &direct_cfg,
                    &req_rel,
                    &dest_clone,
                )
                .await
            });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Ok(saved_path)) => {
                            let msg = if this.language == Language::Chinese {
                                format!("已下载副本到 {}", saved_path.display())
                            } else {
                                format!("Downloaded a copy to {}", saved_path.display())
                            };
                            this.review_ui.review_action_notice = msg.clone();
                            this.status_message = msg;
                        }
                        Ok(Err(err)) => {
                            this.review_ui.review_action_notice =
                                format!("Download failed: {err:#}");
                        }
                        Err(err) => {
                            this.review_ui.review_action_notice = format!("Download failed: {err}");
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if let Some(sid) = self.session.remote_sandbox_id.clone() {
            let client = match self.current_remote_sandbox_client(cx) {
                Ok(c) => c,
                Err(err) => {
                    self.review_ui.review_action_notice = err.to_string();
                    cx.notify();
                    return;
                }
            };
            let req_rel = clean.clone();
            let dest_clone = dest_dir.clone();
            let worker = self.runtime.spawn(async move {
                let content = client.read_file(&sid, &req_rel).await?;
                tokio::fs::create_dir_all(&dest_clone).await?;
                let target =
                    cnx_runtime::ssh_bridge::resolve_unique_download_dest(&dest_clone, &req_rel);
                tokio::fs::write(&target, content.as_bytes()).await?;
                Ok::<std::path::PathBuf, anyhow::Error>(target)
            });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Ok(saved_path)) => {
                            let msg = if this.language == Language::Chinese {
                                format!("已下载副本到 {}", saved_path.display())
                            } else {
                                format!("Downloaded a copy to {}", saved_path.display())
                            };
                            this.review_ui.review_action_notice = msg.clone();
                            this.status_message = msg;
                        }
                        Ok(Err(err)) => {
                            this.review_ui.review_action_notice =
                                format!("Download failed: {err:#}");
                        }
                        Err(err) => {
                            this.review_ui.review_action_notice = format!("Download failed: {err}");
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub fn poll_open_file_preview_disk_changes(&mut self, cx: &mut Context<Self>) {
        // Automatically harvest any newly connected MCP tool catalogs into persistent cache
        // so subsequent app launches boot Stdio MCP servers lazily with zero child processes.
        let live_catalogs = self.mcp_manager.connected_tool_catalogs();
        let mut mcp_cache_updated = false;
        for (srv_id, tools) in live_catalogs {
            let needs_update = self
                .preferences
                .mcp_cached_tools
                .get(&srv_id)
                .is_none_or(|prev| prev.len() != tools.len());
            if needs_update {
                self.preferences.mcp_cached_tools.insert(srv_id, tools);
                mcp_cache_updated = true;
            }
        }
        if mcp_cache_updated {
            self.persist_active_session();
        }

        if self.ws_ops.preview_edit_mode
            || self.session.remote_sandbox_id.is_some()
            || self.effective_direct_remote().enabled
        {
            return;
        }
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            self.aux_ui.open_file_disk_stamp = None;
            return;
        };
        let ws = self.active_workspace_dir();
        let full = cnx_protocol::paths::join_relative_components(&ws, std::path::Path::new(&rel));
        let Ok(meta) = std::fs::metadata(&full) else {
            return;
        };
        let len = meta.len();
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let next_stamp = (rel.clone(), len, mtime_ns);
        match &self.aux_ui.open_file_disk_stamp {
            Some(prev) if prev.0 == rel && (prev.1 != len || prev.2 != mtime_ns) => {
                self.aux_ui.open_file_disk_stamp = Some(next_stamp);
                let keep_line = self.ws_ops.preview_line_start;
                self.open_file_preview_with_line(rel, keep_line, cx);
            }
            Some(prev) if prev == &next_stamp => {}
            _ => {
                self.aux_ui.open_file_disk_stamp = Some(next_stamp);
            }
        }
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
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        self.preferences.update_repo = sr.update_repo_input.read(cx).value().trim().to_string();
        self.schedule_save(cx);
        self.sync_remote.update_notice = self
            .tr("更新源仓库已保存", "Release repository saved")
            .into();
        cx.notify();
    }

    pub fn toggle_auto_check_updates(&mut self, cx: &mut Context<Self>) {
        self.preferences.auto_check_updates = !self.preferences.auto_check_updates;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_update_app_when_idle(&mut self, cx: &mut Context<Self>) {
        self.preferences.update_app_when_idle = !self.preferences.update_app_when_idle;
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn maybe_trigger_idle_app_update(&mut self, cx: &mut Context<Self>) {
        if self.public_updates_blocked_by_policy() {
            return;
        }
        let effective_repo = if self.preferences.update_repo.trim().is_empty() {
            cnx_runtime::AppIdentity::github_repo()
        } else {
            self.preferences.update_repo.trim().to_string()
        };
        if !self.preferences.update_app_when_idle
            || self.is_executing
            || !self.active_runs.is_empty()
            || self.sync_remote.update_checking
            || self.sync_remote.update_downloading
            || effective_repo.trim().is_empty()
        {
            return;
        }
        if self.native_ui.last_user_activity_at.elapsed() < std::time::Duration::from_secs(15 * 60)
        {
            return;
        }
        self.native_ui.last_user_activity_at = std::time::Instant::now();
        if self.sync_remote.update_downloaded_path.is_some() {
            self.open_downloaded_update(cx);
        } else if self
            .sync_remote
            .update_info
            .as_ref()
            .is_some_and(|info| info.has_update)
        {
            self.download_available_update(cx);
        } else {
            self.check_for_updates_now(cx);
        }
    }

    fn public_updates_blocked_by_policy(&self) -> bool {
        let policy = cnx_app::global_deployment_store().policy();
        policy.managed
            && (!policy.gateway.allow_public_updates
                || policy.lifecycle.update_channel != cnx_protocol::UpdateChannel::PublicGithub)
    }

    pub fn check_for_updates_now(&mut self, cx: &mut Context<Self>) {
        if self.sync_remote.update_checking {
            return;
        }
        if self.public_updates_blocked_by_policy() {
            self.sync_remote.update_notice = self
                .tr(
                    "公共 GitHub 更新检查已被企业部署策略禁用",
                    "Public GitHub update checks are disabled by the managed deployment policy",
                )
                .into();
            cx.notify();
            return;
        }
        let typed = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|sr| sr.update_repo_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let repo = if !typed.is_empty() {
            self.preferences.update_repo = typed.clone();
            self.schedule_save(cx);
            typed
        } else if !self.preferences.update_repo.trim().is_empty() {
            self.preferences.update_repo.trim().to_string()
        } else {
            cnx_runtime::AppIdentity::github_repo()
        };
        if repo.is_empty() {
            self.sync_remote.update_notice = self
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
        self.sync_remote.update_checking = true;
        self.sync_remote.update_notice = self
            .tr(
                "正在检查 GitHub Releases 最新版本...",
                "Checking GitHub Releases...",
            )
            .into();
        let worker = self.runtime.spawn(async move {
            cnx_runtime::updater::check_github_release(&repo, &current, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.update_checking = false;
                match res {
                    Ok(Ok(info)) => {
                        this.sync_remote.update_notice = if info.has_update {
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
                        this.sync_remote.update_info = Some(info);
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.update_notice = format!(
                            "Update check failed: {err}{}",
                            this.gh_proxy_recovery_hint()
                        )
                    }
                    Err(err) => {
                        this.sync_remote.update_notice = format!("Update task error: {err}")
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn download_available_update(&mut self, cx: &mut Context<Self>) {
        if self.sync_remote.update_downloading {
            return;
        }
        let Some(info) = self.sync_remote.update_info.clone() else {
            return;
        };
        let Some(asset) = info.matched_asset else {
            if !info.release_url.is_empty() {
                let _ = crate::open_external::open_external_url(&info.release_url);
            }
            return;
        };
        let checksum = info.checksum_asset;
        let proxy = self.preferences.proxy.clone();
        let dest = cnx_runtime::updater::default_updates_download_dir();
        self.sync_remote.update_downloading = true;
        self.sync_remote.update_notice = if self.language == Language::Chinese {
            format!("正在下载安装包 {}（含 SHA-256 校验）...", asset.name)
        } else {
            format!("Downloading {} (with SHA-256 verification)...", asset.name)
        };
        let worker = self.runtime.spawn(async move {
            let path = cnx_runtime::updater::download_release_asset(
                &asset,
                checksum.as_ref(),
                &dest,
                &proxy,
            )
            .await?;
            let report = cnx_runtime::updater::verify_downloaded_installer_package(&path)?;
            Ok::<_, anyhow::Error>((path, report))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.update_downloading = false;
                match res {
                    Ok(Ok((path, report))) => {
                        this.sync_remote.update_notice = if this.language == Language::Chinese {
                            if report.signature_verified {
                                format!(
                                    "下载并校验完成（SHA-256 + 数字签名已验证：{}）：{}",
                                    report.signer_summary,
                                    path.display()
                                )
                            } else {
                                format!(
                                    "下载并校验完成（SHA-256 + 安装包结构已验证，未附带代码签名）：{}",
                                    path.display()
                                )
                            }
                        } else {
                            format!(
                                "Downloaded & verified ({}): {}",
                                report.signer_summary,
                                path.display()
                            )
                        };
                        this.sync_remote.update_downloaded_path = Some(path);
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.update_notice =
                            format!("Download failed: {err}{}", this.gh_proxy_recovery_hint())
                    }
                    Err(err) => this.sync_remote.update_notice = format!("Download error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_downloaded_update(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.sync_remote.update_downloaded_path.clone() else {
            return;
        };
        if let Err(err) = cnx_runtime::updater::verify_downloaded_installer_package(&path) {
            let _ = std::fs::remove_file(&path);
            self.sync_remote.update_downloaded_path = None;
            self.sync_remote.update_notice = if self.language == Language::Chinese {
                format!("安全拦截：安装包完整性或数字签名校验失败，已阻止启动（{err}）")
            } else {
                format!(
                    "Security block: installer integrity or signature verification failed ({err})"
                )
            };
            cx.notify();
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = cx;
            let _ = std::process::Command::new("open").arg(&path).spawn();
        }
        #[cfg(target_os = "windows")]
        {
            let is_exe = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
            if is_exe {
                self.persist_active_session();
                let mut cmd = std::process::Command::new(&path);
                cnx_protocol::process::hide_std_console_window(&mut cmd);
                cmd.arg("/CLOSEAPPLICATIONS");
                if cmd.spawn().is_ok() {
                    cx.quit();
                    return;
                }
            }
            let _ = std::process::Command::new("explorer").arg(&path).spawn();
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = cx;
            let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
        }
    }

    // ── Multi-Root Coordinated Workspaces ───────────────────────────────────

    pub fn add_additional_workspace_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_sync_remote_inputs(window, cx);
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let raw = sr.extra_repo_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let pb = PathBuf::from(&raw);
        if !pb.exists() || !pb.is_dir() {
            self.sync_remote.multi_root_notice = self
                .tr(
                    "目录不存在，请填写有效的本地仓库路径",
                    "Directory does not exist",
                )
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
            self.ws_index.workspace_files_loaded = false;
            self.schedule_save(cx);
        }
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            sr.extra_repo_input
                .update(cx, |i, cx| i.set_value("", window, cx));
        }
        self.ensure_workspace_files_loaded(cx);
        self.refresh_multi_root_statuses(cx);
        self.refresh_review(cx);
    }

    pub fn pick_and_attach_additional_workspace(&mut self, cx: &mut Context<Self>) {
        let prompt = self
            .tr("选择要关联到当前项目的附加目录", "Attach Folder to Project")
            .to_string();
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let primary_canon = std::fs::canonicalize(&this.workspace_dir)
                    .unwrap_or_else(|_| this.workspace_dir.clone());
                let mut added = 0usize;
                for p in paths {
                    if !p.is_dir() {
                        continue;
                    }
                    let canon_pb = std::fs::canonicalize(&p).unwrap_or(p);
                    if canon_pb == primary_canon {
                        continue;
                    }
                    let canonical = canon_pb.to_string_lossy().into_owned();
                    if !this
                        .project_overrides
                        .additional_workspaces
                        .contains(&canonical)
                    {
                        this.project_overrides.additional_workspaces.push(canonical);
                        added += 1;
                    }
                }
                if added > 0 {
                    this.ws_index.workspace_files_loaded = false;
                    this.schedule_save(cx);
                    this.ensure_workspace_files_loaded(cx);
                    this.refresh_multi_root_statuses(cx);
                    this.refresh_review(cx);
                    this.status_message = if this.language == Language::Chinese {
                        format!("已向当前项目关联 {added} 个附加目录")
                    } else {
                        format!("Attached {added} additional folder(s) to project")
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn remove_additional_workspace(&mut self, root_str: &str, cx: &mut Context<Self>) {
        self.project_overrides
            .additional_workspaces
            .retain(|p| p != root_str);
        self.ws_index.workspace_files_loaded = false;
        self.schedule_save(cx);
        self.ensure_workspace_files_loaded(cx);
        self.refresh_multi_root_statuses(cx);
        self.refresh_review(cx);
    }

    /// Splits attached files into `(primary_workspace_files, optional_secondary_folders_block)`
    /// so `@[folder]/path` mentions from `additional_workspaces` resolve safely inside their root.
    pub(crate) fn expand_additional_workspace_attached_files(
        &self,
        files: Vec<String>,
    ) -> (Vec<String>, Option<String>) {
        if files.is_empty() || self.project_overrides.additional_workspaces.is_empty() {
            return (files, None);
        }
        let extra_roots: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        let labeled = crate::review::labeled_extra_roots(&self.workspace_dir, &extra_roots);
        if labeled.is_empty() {
            return (files, None);
        }

        let mut primary_files = Vec::new();
        let mut extra_blocks = Vec::new();
        for f in files {
            let parsed = f.strip_prefix('[').and_then(|rest| rest.split_once("]/"));
            if let Some((lbl, inner_rel)) = parsed {
                if let Some((_, root_path)) = labeled.iter().find(|(el, _)| el == lbl) {
                    let rel = std::path::Path::new(inner_rel);
                    if !rel.is_absolute()
                        && !rel
                            .components()
                            .any(|c| matches!(c, std::path::Component::ParentDir))
                    {
                        let candidate = root_path.join(rel);
                        if let Ok(canon_target) = std::fs::canonicalize(&candidate) {
                            if canon_target.starts_with(root_path) {
                                if let Ok(bytes) = crate::execution::read_file_bytes_bounded(
                                    &canon_target,
                                    32 * 1024,
                                ) {
                                    if let Ok(text) = std::str::from_utf8(&bytes) {
                                        extra_blocks.push(format!(
                                            "### Attached Folder File: [{lbl}]/{inner_rel}\n```\n{text}\n```"
                                        ));
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            primary_files.push(f);
        }

        let block = (!extra_blocks.is_empty()).then(|| {
            format!(
                "[Referenced Attached-Folder Files:]\n{}",
                extra_blocks.join("\n\n")
            )
        });
        (primary_files, block)
    }

    pub fn refresh_multi_root_statuses(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        self.sync_remote.multi_root_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || cnx_runtime::multi_root::inspect_additional_repos(&roots));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.multi_root_busy = false;
                if let Ok(statuses) = res {
                    this.sync_remote.multi_root_statuses = statuses;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn batch_commit_multi_root_repos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync_remote.multi_root_busy {
            return;
        }
        let msg = self
            .review_ui
            .review_commit_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if msg.is_empty() {
            self.sync_remote.multi_root_notice = self
                .tr(
                    "请先在右侧 Commit 输入框填写提交说明",
                    "Enter a commit message first",
                )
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
        self.sync_remote.multi_root_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::multi_root::batch_commit_repositories(&roots, &msg)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.sync_remote.multi_root_busy = false;
                    if let Ok(outcomes) = res {
                        let ok_count = outcomes.iter().filter(|(_, r)| r.is_ok()).count();
                        let fail_count = outcomes.len().saturating_sub(ok_count);
                        this.sync_remote.multi_root_notice = format!(
                            "{}: {} ok, {} failed",
                            this.tr("批量提交完成", "Batch commit complete"),
                            ok_count,
                            fail_count
                        );
                        if fail_count == 0 {
                            this.review_ui
                                .review_commit_input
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

    // ── Local @docs Reference Docs, PDF/Office Ingest & Repo Wiki ───────────

    pub fn refresh_cached_docs_async(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let dir = cnx_runtime::default_docs_cache_dir();
        let worker = self.runtime.spawn_blocking(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let sync_err = cnx_runtime::sync_workspace_wiki_and_docs_manifest(&ws, &dir)
                    .err()
                    .map(|e| format!("{e:#}"));
                let entries = cnx_runtime::list_cached_docs_for_workspace(&dir, Some(&ws));
                (entries, sync_err)
            }))
            .map_err(|_| "Docs cache refresh panicked".to_string())
        });
        cx.spawn(async move |this, cx| {
            let joined = worker.await;
            let _ = this.update(cx, |this, cx| {
                match joined {
                    Ok(Ok((entries, sync_err))) => {
                        this.sync_remote.cached_docs = entries;
                        *this.caches.context_xray_cache.borrow_mut() = None;
                        if let Some(err) = sync_err {
                            tracing::warn!("refresh_cached_docs_async sync warning: {err}");
                            this.status_message = err.clone();
                            this.push_toast(
                                crate::toast_stack::ToastKind::Warning,
                                this.tr("资料库同步部分失败", "Docs library sync warning")
                                    .to_string(),
                                Some(err),
                                cx,
                            );
                        }
                    }
                    Ok(Err(err)) => {
                        tracing::error!("refresh_cached_docs_async failed: {err}");
                        this.status_message = err.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("打开或刷新资料库失败", "Failed to refresh docs library")
                                .to_string(),
                            Some(err),
                            cx,
                        );
                    }
                    Err(join_err) => {
                        let msg = join_err.to_string();
                        tracing::error!("refresh_cached_docs_async task join error: {msg}");
                        this.status_message = msg.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("资料库后台任务异常退出", "Docs library task crashed")
                                .to_string(),
                            Some(msg),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_doc_cache_scope(&mut self, cx: &mut Context<Self>) {
        self.sync_remote.doc_scope_workspace = !self.sync_remote.doc_scope_workspace;
        cx.notify();
    }

    pub fn fetch_and_cache_doc_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync_remote.doc_cache_busy {
            return;
        }
        self.ensure_sync_remote_inputs(window, cx);
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let url = sr.doc_url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            return;
        }
        let slug_val = sr.doc_slug_input.read(cx).value().trim().to_string();
        let slug_hint = (!slug_val.is_empty()).then_some(slug_val);
        let dir = cnx_runtime::default_docs_cache_dir();
        let proxy = self.preferences.proxy.clone();
        let ws = self.active_workspace_dir();
        let scope: &'static str = if self.sync_remote.doc_scope_workspace {
            "workspace"
        } else {
            "global"
        };
        self.sync_remote.doc_cache_busy = true;
        self.sync_remote.doc_cache_notice = self
            .tr(
                "正在探测 llms.txt 并抓取多页技术文档入库...",
                "Probing llms.txt & indexing multi-page documentation...",
            )
            .into();
        let worker = self.runtime.spawn(async move {
            let entry = cnx_runtime::fetch_and_cache_doc_scoped(
                &url,
                slug_hint.as_deref(),
                scope,
                Some(&ws),
                &dir,
                &proxy,
            )
            .await?;
            let entries = cnx_runtime::list_cached_docs_for_workspace(&dir, Some(&ws));
            Ok::<_, anyhow::Error>((entry, entries))
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.sync_remote.doc_cache_busy = false;
                    match res {
                        Ok(Ok((entry, entries))) => {
                            if let Some(sr) = this.sync_remote.inputs.as_ref() {
                                let (url_in, slug_in) =
                                    (sr.doc_url_input.clone(), sr.doc_slug_input.clone());
                                url_in.update(cx, |i, cx| i.set_value("", window, cx));
                                slug_in.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.sync_remote.cached_docs = entries;
                            *this.caches.context_xray_cache.borrow_mut() = None;
                            this.sync_remote.doc_cache_notice = format!(
                                "{} @doc:{} [{} · {} docs · {} chunks]",
                                this.tr("已建立离线索引", "Indexed doc"),
                                entry.slug,
                                entry.kind_badge(),
                                entry.doc_count,
                                entry.chunk_count
                            );
                        }
                        Ok(Err(err)) => {
                            this.sync_remote.doc_cache_notice = format!("Doc fetch failed: {err}")
                        }
                        Err(err) => {
                            this.sync_remote.doc_cache_notice = format!("Doc task error: {err}")
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn import_local_files_to_kb_action(&mut self, directories: bool, cx: &mut Context<Self>) {
        if self.sync_remote.doc_cache_busy {
            return;
        }
        let prompt_lbl = if directories {
            self.tr(
                "选择要索引的参考资料目录",
                "Select reference docs folder(s)",
            )
        } else {
            self.tr(
                "选择参考文档 (MD / PDF / Word / Excel / PPT / OpenAPI / SQL)",
                "Select reference docs (MD / PDF / Office / OpenAPI / SQL)",
            )
        };
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: !directories,
            directories,
            multiple: true,
            prompt: Some(prompt_lbl.into()),
        });
        let ws = self.active_workspace_dir();
        let scope: &'static str = if self.sync_remote.doc_scope_workspace {
            "workspace"
        } else {
            "global"
        };
        let dir = cnx_runtime::default_docs_cache_dir();
        let slug_hint = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|sr| sr.doc_slug_input.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let rt_opt = this
                .update(cx, |this, cx| {
                    this.sync_remote.doc_cache_busy = true;
                    this.sync_remote.doc_cache_notice = this
                        .tr(
                            "正在解析文档标题树与代码块并写入 FTS5 索引...",
                            "Parsing document sections & indexing into FTS5...",
                        )
                        .into();
                    cx.notify();
                    this.runtime.handle().clone()
                })
                .ok();
            let Some(rt) = rt_opt else {
                return;
            };
            let res = rt
                .spawn_blocking(move || {
                    let entry = cnx_runtime::ingest_local_paths_to_kb_sync(
                        &paths,
                        None,
                        slug_hint.as_deref(),
                        None,
                        scope,
                        Some(&ws),
                        &dir,
                    )?;
                    let entries = cnx_runtime::list_cached_docs_for_workspace(&dir, Some(&ws));
                    Ok::<_, anyhow::Error>((entry, entries))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.doc_cache_busy = false;
                match res {
                    Ok(Ok((entry, entries))) => {
                        this.sync_remote.cached_docs = entries;
                        *this.caches.context_xray_cache.borrow_mut() = None;
                        let msg = if this.language == Language::Chinese {
                            format!(
                                "已导入本地资料 @doc:{}（{} 篇文档 · {} 个章节分块）",
                                entry.slug, entry.doc_count, entry.chunk_count
                            )
                        } else {
                            format!(
                                "Indexed local docs @doc:{} ({} doc(s), {} chunks)",
                                entry.slug, entry.doc_count, entry.chunk_count
                            )
                        };
                        this.sync_remote.doc_cache_notice = msg.clone();
                        this.status_message = msg;
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.doc_cache_notice = format!("Import failed: {err}");
                    }
                    Err(err) => {
                        this.sync_remote.doc_cache_notice = format!("Import task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_workspace_wiki_action(&mut self, post_to_chat: bool, cx: &mut Context<Self>) {
        if self.sync_remote.doc_cache_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let dir = cnx_runtime::default_docs_cache_dir();
        self.sync_remote.doc_cache_busy = true;
        self.sync_remote.doc_cache_notice = self
            .tr(
                "正在扫描仓库拓扑并生成/同步 .codex/wiki/*.md...",
                "Synthesizing & indexing .codex/wiki/*.md...",
            )
            .into();
        let worker = self.runtime.spawn_blocking(move || {
            let (entry, _) = cnx_runtime::generate_workspace_wiki_baseline_sync(&ws, &dir)?;
            let entries = cnx_runtime::list_cached_docs_for_workspace(&dir, Some(&ws));
            Ok::<_, anyhow::Error>((entry, entries))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.doc_cache_busy = false;
                match res {
                    Ok(Ok((entry, entries))) => {
                        this.sync_remote.cached_docs = entries;
                        *this.caches.context_xray_cache.borrow_mut() = None;
                        let notice = if this.language == Language::Chinese {
                            format!(
                                "Repo Wiki 已同步：@doc:{}（.codex/wiki/ · {} 篇卡片 · {} 个分块）",
                                entry.slug, entry.doc_count, entry.chunk_count
                            )
                        } else {
                            format!(
                                "Repo Wiki synced: @doc:{} (.codex/wiki/ · {} page(s), {} chunks)",
                                entry.slug, entry.doc_count, entry.chunk_count
                            )
                        };
                        this.sync_remote.doc_cache_notice = notice.clone();
                        this.status_message = notice.clone();
                        if post_to_chat {
                            let msg = if this.language == Language::Chinese {
                                format!(
                                    "**📚 Repo Wiki 已生成并建立索引 (`@doc:{}`)**\n\
                                     - 目录：`.codex/wiki/`（含 `overview.md`、`architecture.md` 等 {} 篇知识卡片，共 {} 个标题树分块）\n\
                                     - 用法：在对话中输入 `@doc:repo-wiki` 或 `/wiki <模块主题>` 让智能体继续深度撰写专项架构卡片；Git 提交 `.codex/wiki/*.md` 即可团队共享。",
                                    entry.slug, entry.doc_count, entry.chunk_count
                                )
                            } else {
                                format!(
                                    "**📚 Repo Wiki Synthesized & Indexed (`@doc:{}`)**\n\
                                     - Path: `.codex/wiki/` ({} card(s), {} heading-tree chunks)\n\
                                     - Usage: Mention `@doc:repo-wiki` in prompts, or run `/wiki <topic>` to generate deep module architecture cards. Commit `.codex/wiki/*.md` to share with your team.",
                                    entry.slug, entry.doc_count, entry.chunk_count
                                )
                            };
                            this.session.messages.push(Message::assistant(msg));
                            this.persist_active_session();
                        }
                    }
                    Ok(Err(err)) => {
                        let e = format!("Wiki sync failed: {err}");
                        this.sync_remote.doc_cache_notice = e.clone();
                        if post_to_chat {
                            this.run_error = Some(e);
                        }
                    }
                    Err(err) => {
                        this.sync_remote.doc_cache_notice = format!("Wiki task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn save_message_to_kb_action(
        &mut self,
        _message_id: &str,
        content: String,
        cx: &mut Context<Self>,
    ) {
        let trimmed = content.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let first_line = trimmed
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("Saved Artifact")
            .trim()
            .trim_start_matches('#')
            .trim();
        let title: String = first_line.chars().take(48).collect();
        let title = if title.is_empty() {
            self.session.title.clone()
        } else {
            title
        };
        let ws = self.active_workspace_dir();
        let is_standalone = crate::projects::is_standalone_workspace(&ws);
        let scope: &'static str = if is_standalone { "global" } else { "workspace" };
        let dir = cnx_runtime::default_docs_cache_dir();
        let worker = self.runtime.spawn_blocking(move || {
            let (entry, saved_path) = cnx_runtime::save_artifact_to_kb_sync(
                &title,
                None,
                &trimmed,
                scope,
                Some(&ws),
                &dir,
            )?;
            let entries = cnx_runtime::list_cached_docs_for_workspace(&dir, Some(&ws));
            Ok::<_, anyhow::Error>((entry, saved_path, entries))
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok((entry, saved_path, entries)) => {
                            this.sync_remote.cached_docs = entries;
                            *this.caches.context_xray_cache.borrow_mut() = None;
                            this.status_message = if this.language == Language::Chinese {
                                format!(
                                    "已沉淀至资料库 @doc:{}（{}）",
                                    entry.slug,
                                    saved_path.display()
                                )
                            } else {
                                format!(
                                    "Saved to Reference Docs as @doc:{} ({})",
                                    entry.slug,
                                    saved_path.display()
                                )
                            };
                        }
                        Err(err) => {
                            this.run_error = Some(format!("Save to Docs failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn delete_cached_doc_entry(&mut self, slug: &str, cx: &mut Context<Self>) {
        let dir = cnx_runtime::default_docs_cache_dir();
        let ws = self.active_workspace_dir();
        let slug_owned = slug.to_string();
        let worker = self.runtime.spawn_blocking(move || {
            let _ = cnx_runtime::delete_cached_doc_for_workspace(&dir, &slug_owned, Some(&ws));
            cnx_runtime::list_cached_docs_for_workspace(&dir, Some(&ws))
        });
        cx.spawn(async move |this, cx| {
            if let Ok(entries) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    this.sync_remote.cached_docs = entries;
                    *this.caches.context_xray_cache.borrow_mut() = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ── Git Merge Conflict Resolution ──────────────────────────────────────

    pub fn resolve_conflict_file_action(
        &mut self,
        rel_path: String,
        take_ours: bool,
        cx: &mut Context<Self>,
    ) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            crate::review::resolve_file_conflicts(&ws, &rel_path, take_ours).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(())) => {
                        this.review_ui.review_action_notice = this
                            .tr("已解决并暂存冲突文件", "Resolved & staged conflicted file")
                            .into();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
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
        let conflicts = self.review.conflicts.clone();
        let worker = cx.background_executor().spawn(async move {
            let mut details = Vec::with_capacity(conflicts.len());
            for rel in conflicts {
                let hunk_count = read_text_file_bounded(&ws.join(&rel), 2 * 1024 * 1024)
                    .map(|raw| crate::review::parse_conflict_hunks(&raw).len())
                    .unwrap_or(0);
                details.push(format!("- {rel} ({hunk_count} conflict hunk(s))"));
            }
            details.join("\n")
        });
        cx.spawn(async move |this, cx| {
            let files = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.is_executing {
                    return;
                }
                let prompt = format!(
                    "There are unresolved Git merge conflicts in the workspace:\n{files}\n\nInspect all conflict markers (`<<<<<<<`, `=======`, `>>>>>>>`), resolve them preserving both intents cleanly, remove all conflict markers, stage the resolved files, and run relevant tests to verify."
                );
                this.submit_prompt(prompt, cx);
            });
        })
        .detach();
    }

    // ── Workspace Full-Text Code Search ─────────────────────────────────────

    pub fn toggle_ws_search_regex(&mut self, cx: &mut Context<Self>) {
        self.ws_ops.ws_search_regex = !self.ws_ops.ws_search_regex;
        cx.notify();
    }

    pub fn toggle_ws_search_case(&mut self, cx: &mut Context<Self>) {
        self.ws_ops.ws_search_case = !self.ws_ops.ws_search_case;
        cx.notify();
    }

    pub fn toggle_ws_search_hybrid(&mut self, cx: &mut Context<Self>) {
        self.ws_ops.ws_search_hybrid = !self.ws_ops.ws_search_hybrid;
        cx.notify();
    }

    pub fn reindex_workspace_action(&mut self, cx: &mut Context<Self>) {
        if self.ws_ops.ws_search_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.ws_ops.ws_search_busy = true;
        self.ws_ops.ws_search_notice = self
            .tr("正在增量重建索引...", "Reindexing codebase...")
            .into();
        let worker = self.runtime.spawn(async move {
            let ws_sync = ws.clone();
            let mut idx = tokio::task::spawn_blocking(move || -> anyhow::Result<(cnx_runtime::CodebaseIndex, cnx_runtime::IndexSyncStats)> {
                let mut idx = cnx_runtime::CodebaseIndex::open_for_workspace(&ws_sync)?;
                let stats = idx.sync_workspace(&ws_sync)?;
                Ok((idx, stats))
            })
            .await??;
            if let Some(cfg) = cnx_runtime::EmbeddingConfig::from_environment() {
                let _ = idx.0.embed_missing_chunks(&cfg, 64).await;
            }
            Ok::<_, anyhow::Error>(idx.1)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.ws_search_busy = false;
                match res {
                    Ok(Ok(stats)) => {
                        this.ws_ops.ws_search_notice = if this.language == Language::Chinese {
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
                        this.ws_ops.ws_index_stats = Some(stats);
                    }
                    Ok(Err(err)) => this.ws_ops.ws_search_notice = err.to_string(),
                    Err(err) => this.ws_ops.ws_search_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn run_workspace_search(&mut self, cx: &mut Context<Self>) {
        if self.ws_ops.ws_search_busy {
            return;
        }
        let query = self
            .ws_ops
            .ws_search_query_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if query.is_empty() {
            self.ws_ops.ws_search_results = Arc::new(Vec::new());
            self.ws_ops.ws_hybrid_results.clear();
            cx.notify();
            return;
        }
        let path_filter = self
            .ws_ops
            .ws_search_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let use_regex = self.ws_ops.ws_search_regex;
        let case_sensitive = self.ws_ops.ws_search_case;
        let use_hybrid = self.ws_ops.ws_search_hybrid;
        let ws = self.active_workspace_dir();
        self.ws_ops.ws_search_busy = true;
        self.ws_ops.ws_search_notice.clear();
        if use_hybrid {
            let worker = self.runtime.spawn(async move {
                let ws_sync = ws.clone();
                let (mut idx, stats) = tokio::task::spawn_blocking(move || -> anyhow::Result<(cnx_runtime::CodebaseIndex, cnx_runtime::IndexSyncStats)> {
                    let mut idx = cnx_runtime::CodebaseIndex::open_for_workspace(&ws_sync)?;
                    let stats = idx.sync_workspace(&ws_sync)?;
                    Ok((idx, stats))
                })
                .await??;
                let embed_cfg = cnx_runtime::EmbeddingConfig::from_environment();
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
                    this.ws_ops.ws_search_busy = false;
                    match res {
                        Ok(Ok((stats, hits))) => {
                            this.ws_ops.ws_index_stats = Some(stats);
                            this.ws_ops.ws_search_notice = if this.language == Language::Chinese {
                                format!("混合索引命中 {} 个代码块", hits.len())
                            } else {
                                format!("Hybrid index returned {} chunk(s)", hits.len())
                            };
                            this.ws_ops.ws_hybrid_results = hits;
                            this.ws_ops.ws_search_results = Arc::new(Vec::new());
                        }
                        Ok(Err(err)) => this.ws_ops.ws_search_notice = err.to_string(),
                        Err(err) => this.ws_ops.ws_search_notice = err.to_string(),
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::workspace_search::search_workspace_text(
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
                this.ws_ops.ws_search_busy = false;
                match res {
                    Ok(Ok(hits)) => {
                        this.ws_ops.ws_search_notice = if this.language == Language::Chinese {
                            format!("找到 {} 处匹配", hits.len())
                        } else {
                            format!("Found {} match(es)", hits.len())
                        };
                        this.ws_ops.ws_search_results = Arc::new(hits);
                        this.ws_ops.ws_hybrid_results.clear();
                    }
                    Ok(Err(err)) => this.ws_ops.ws_search_notice = err.to_string(),
                    Err(err) => this.ws_ops.ws_search_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Custom Slash Prompt Templates ───────────────────────────────────────

    pub fn refresh_custom_prompts(&mut self) {
        self.skill_prompt.custom_prompts =
            cnx_runtime::custom_prompts::discover_custom_prompts_with_builtins(
                &self.workspace_dir,
                cnx_runtime::workspace_context::user_home_dir().as_deref(),
            );
    }

    pub fn export_builtin_cua_prompts_to_workspace(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        match cnx_runtime::install_builtin_cua_prompts(&ws) {
            Ok(written) => {
                self.refresh_custom_prompts();
                self.skill_prompt.prompt_notice = if written.is_empty() {
                    self.tr(
                        ".codex/prompts/cua-*.md 已存在，未覆盖现有自定义模板",
                        ".codex/prompts/cua-*.md already present; preserved existing files",
                    )
                    .into()
                } else if self.language == Language::Chinese {
                    format!(
                        "已导出 {} 个 Cua 2.0 跨应用斜杠模板至 .codex/prompts/",
                        written.len()
                    )
                } else {
                    format!(
                        "Exported {} Cua 2.0 cross-app slash templates to .codex/prompts/",
                        written.len()
                    )
                };
            }
            Err(err) => {
                self.skill_prompt.prompt_notice = err.to_string();
            }
        }
        cx.notify();
    }

    pub fn save_custom_prompt_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_skill_prompt_inputs(window, cx);
        let Some(sp) = self.skill_prompt.inputs.as_ref() else {
            return;
        };
        let name = sp.prompt_name_input.read(cx).value().trim().to_string();
        let desc = sp.prompt_desc_input.read(cx).value().trim().to_string();
        let body = sp.prompt_body_input.read(cx).value().to_string();
        match cnx_runtime::custom_prompts::save_custom_prompt(
            &self.workspace_dir,
            &name,
            &desc,
            &body,
        ) {
            Ok(path) => {
                if let Some(sp) = self.skill_prompt.inputs.as_ref() {
                    let (n_in, d_in, b_in) = (
                        sp.prompt_name_input.clone(),
                        sp.prompt_desc_input.clone(),
                        sp.prompt_body_input.clone(),
                    );
                    n_in.update(cx, |i, cx| i.set_value("", window, cx));
                    d_in.update(cx, |i, cx| i.set_value("", window, cx));
                    b_in.update(cx, |i, cx| i.set_value("", window, cx));
                }
                self.refresh_custom_prompts();
                self.skill_prompt.prompt_notice =
                    format!("Saved prompt template: {}", path.display());
            }
            Err(err) => self.skill_prompt.prompt_notice = err.to_string(),
        }
        cx.notify();
    }

    pub fn delete_custom_prompt_entry(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let _ = cnx_runtime::custom_prompts::delete_custom_prompt(&path);
        self.refresh_custom_prompts();
        cx.notify();
    }

    pub fn toggle_prompt_library(&mut self, cx: &mut Context<Self>) {
        self.skill_prompt.prompt_library_open = !self.skill_prompt.prompt_library_open;
        if self.skill_prompt.prompt_library_open {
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
        let Some(tmpl) = self.skill_prompt.custom_prompts.get(idx).cloned() else {
            return;
        };
        self.skill_prompt.prompt_selected_idx = Some(idx);
        let vars = cnx_runtime::extract_template_variables(&tmpl.body);
        self.skill_prompt.prompt_var_inputs = vars
            .into_iter()
            .map(|name| {
                let ph = name.clone();
                let entity = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
                (name, entity)
            })
            .collect();
        cx.notify();
    }

    pub fn insert_selected_prompt_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.skill_prompt.prompt_selected_idx else {
            return;
        };
        let Some(tmpl) = self.skill_prompt.custom_prompts.get(idx).cloned() else {
            return;
        };
        let mut values = std::collections::HashMap::new();
        for (name, input) in &self.skill_prompt.prompt_var_inputs {
            values.insert(name.clone(), input.read(cx).value().to_string());
        }
        let rendered = cnx_runtime::render_prompt_template(&tmpl.body, &values);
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
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), next);
        self.skill_prompt.prompt_library_open = false;
        cx.notify();
    }

    pub fn save_composer_as_team_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_skill_prompt_inputs(window, cx);
        let Some(sp) = self.skill_prompt.inputs.as_ref() else {
            return;
        };
        let body = self.input_state.read(cx).value().to_string();
        let name = sp.prompt_new_name_input.read(cx).value().trim().to_string();
        let desc = sp.prompt_new_desc_input.read(cx).value().trim().to_string();
        if name.is_empty() || body.trim().is_empty() {
            self.skill_prompt.prompt_notice = self
                .tr(
                    "请输入模板名称并确保输入框中有提示词内容",
                    "Enter a template name and non-empty composer text first",
                )
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        match cnx_runtime::save_workspace_prompt_template(&ws, &name, &desc, &body) {
            Ok(path) => {
                if let Some(sp) = self.skill_prompt.inputs.as_ref() {
                    let (n_in, d_in) = (
                        sp.prompt_new_name_input.clone(),
                        sp.prompt_new_desc_input.clone(),
                    );
                    n_in.update(cx, |i, cx| i.set_value("", window, cx));
                    d_in.update(cx, |i, cx| i.set_value("", window, cx));
                }
                self.refresh_custom_prompts();
                self.skill_prompt.prompt_notice = if self.language == Language::Chinese {
                    format!("已保存团队模板至 {}", path.display())
                } else {
                    format!("Saved team prompt to {}", path.display())
                };
            }
            Err(err) => {
                self.skill_prompt.prompt_notice = err.to_string();
            }
        }
        cx.notify();
    }

    // ── Subagent Profile Editor ─────────────────────────────────────────────

    pub fn save_subagent_profile_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .aux_ui
            .subagent_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let desc = self
            .aux_ui
            .subagent_desc_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let tools_raw = self
            .aux_ui
            .subagent_tools_input
            .read(cx)
            .value()
            .to_string();
        let tools: Vec<String> = tools_raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let prompt = self
            .aux_ui
            .subagent_prompt_input
            .read(cx)
            .value()
            .to_string();
        match cnx_runtime::workspace_context::save_subagent_profile(
            &self.workspace_dir,
            &name,
            &desc,
            &prompt,
            &tools,
            Some(12),
        ) {
            Ok(path) => {
                self.aux_ui
                    .subagent_name_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.aux_ui
                    .subagent_desc_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.aux_ui
                    .subagent_tools_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.aux_ui
                    .subagent_prompt_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.invalidate_subagent_profiles_cache();
                self.aux_ui.subagent_notice = format!("Saved subagent: {}", path.display());
            }
            Err(err) => self.aux_ui.subagent_notice = err.to_string(),
        }
        cx.notify();
    }

    pub fn delete_subagent_profile_entry(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let _ = cnx_runtime::workspace_context::delete_subagent_profile(&path);
        self.invalidate_subagent_profiles_cache();
        cx.notify();
    }

    // ── GitHub Actions Run Dispatch & Fix ───────────────────────────────────

    pub fn trigger_gh_workflow_action(&mut self, workflow_name: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_actions_notice = format!("Dispatching {workflow_name}...");
        let worker = self
            .runtime
            .spawn_blocking(move || github::trigger_workflow_dispatch(&ws, &workflow_name, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(_)) => {
                        this.gh.gh_actions_notice = this
                            .tr(
                                "已触发 GitHub Actions 工作流",
                                "Workflow dispatch triggered",
                            )
                            .into();
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_actions_notice = format!("Dispatch failed: {err}"),
                    Err(err) => this.gh.gh_actions_notice = format!("Dispatch error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn trigger_gh_workflow_with_inputs_action(
        &mut self,
        workflow_file: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let inputs_raw = self
            .gh
            .inputs
            .as_ref()
            .map(|g| g.gh_wf_inputs_input.read(cx).value().to_string())
            .unwrap_or_default();
        let mut pairs = github::parse_workflow_input_pairs(&inputs_raw);
        if pairs.is_empty() {
            if let Some(spec) = self
                .gh
                .gh_local_workflows
                .iter()
                .find(|w| w.file_name == workflow_file)
            {
                for (k, def) in &spec.inputs {
                    if !def.is_empty() {
                        pairs.push((k.clone(), def.clone()));
                    }
                }
            }
        }
        self.gh.gh_actions_notice = format!("Dispatching {workflow_file}...");
        let worker = self.runtime.spawn_blocking(move || {
            github::trigger_workflow_dispatch_with_inputs(&ws, &workflow_file, None, &pairs, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(_)) => {
                        this.gh.gh_actions_notice = this
                            .tr(
                                "已带参触发 GitHub Actions 工作流",
                                "Triggered workflow_dispatch with inputs",
                            )
                            .into();
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_actions_notice = format!("Dispatch failed: {err}"),
                    Err(err) => this.gh.gh_actions_notice = format!("Dispatch error: {err}"),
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
        self.gh.gh_actions_notice = format!("Fetching failed logs for run #{run_id}...");
        let worker = self.runtime.spawn_blocking(move || {
            github::fetch_workflow_run_failed_logs(&ws, run_id, &proxy).unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_actions_notice.clear();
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
        let mut file_hints: Vec<String> = Vec::new();
        if let Some(sel) = self.ws_ops.selected_preview_file.as_ref() {
            file_hints.push(sel.clone());
        }
        file_hints.extend(self.active_draft_files().iter().cloned());
        file_hints.extend(self.ws_index.workspace_files.iter().take(24).cloned());
        let sym_hints: Vec<String> = self
            .ws_index
            .workspace_symbols
            .iter()
            .take(36)
            .map(|s| s.name.clone())
            .collect();
        cfg.initial_prompt =
            crate::voice_input::build_code_vocabulary_prompt(&file_hints, &sym_hints, 320);
        cfg
    }

    pub fn apply_voice_preferences(&mut self) {
        let cfg = self.effective_voice_config();
        self.native_ui.whisper_status = crate::voice_input::detect_whisper_cli(&cfg.binary_path);
        self.native_ui.voice_input.update_config(cfg);
    }

    pub fn save_voice_settings(&mut self, cx: &mut Context<Self>) {
        self.preferences.voice_cli_path = self
            .aux_ui
            .voice_cli_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.preferences.voice_model_path = self
            .aux_ui
            .voice_model_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let lang = self
            .aux_ui
            .voice_lang_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.preferences.voice_language = if lang.is_empty() { "auto".into() } else { lang };
        self.apply_voice_preferences();
        self.schedule_save(cx);
        self.aux_ui.voice_notice = self
            .tr(
                "语音与 Whisper 配置已保存",
                "Voice & Whisper settings saved",
            )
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
        if self.aux_ui.voice_download_busy {
            return;
        }
        let dir = cnx_runtime::voice_models::default_whisper_models_dir();
        let proxy = self.preferences.proxy.clone();
        self.aux_ui.voice_download_busy = true;
        self.aux_ui.voice_notice = format!("Downloading Whisper model ({preset_id})...");
        let worker = self.runtime.spawn(async move {
            cnx_runtime::voice_models::download_whisper_model(preset_id, &dir, &proxy).await
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.aux_ui.voice_download_busy = false;
                    match res {
                        Ok(Ok(path)) => {
                            let path_str = path.to_string_lossy().into_owned();
                            this.preferences.voice_model_path = path_str.clone();
                            this.aux_ui
                                .voice_model_input
                                .update(cx, |i, cx| i.set_value(path_str.clone(), window, cx));
                            this.apply_voice_preferences();
                            this.schedule_save(cx);
                            this.aux_ui.voice_notice = format!("Model ready: {path_str}");
                        }
                        Ok(Err(err)) => {
                            this.aux_ui.voice_notice = format!("Download failed: {err}")
                        }
                        Err(err) => this.aux_ui.voice_notice = format!("Download error: {err}"),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    // ── Custom Shortcuts ────────────────────────────────────────────────────

    pub fn save_shortcut_override(&mut self, cx: &mut Context<Self>) {
        let combo = self
            .aux_ui
            .shortcut_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if combo.is_empty() {
            return;
        }
        let key = self.aux_ui.shortcut_action_selected.clone();
        if let Some(conflict) =
            detect_shortcut_conflict(&key, &combo, &self.preferences.keybinding_overrides)
        {
            self.aux_ui.shortcut_notice = if self.language == Language::Chinese {
                format!("快捷键冲突：`{combo}` 已被 `{conflict}` 占用，请换一个组合键。")
            } else {
                format!("Shortcut conflict: `{combo}` is already bound to `{conflict}`.")
            };
            cx.notify();
            return;
        }
        self.preferences
            .keybinding_overrides
            .insert(key.clone(), combo.clone());
        apply_custom_keybindings(&self.preferences.keybinding_overrides, cx);
        self.schedule_save(cx);
        self.aux_ui.shortcut_notice = format!("Bound {key} -> {combo}");
        cx.notify();
    }

    pub fn reset_shortcut_overrides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.keybinding_overrides.clear();
        self.aux_ui
            .shortcut_key_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        bind_keys(cx);
        self.schedule_save(cx);
        self.aux_ui.shortcut_notice = self
            .tr(
                "已恢复默认快捷键（重启窗口后完整清理）",
                "Reset to default shortcuts",
            )
            .into();
        cx.notify();
    }

    // ── IDE Open-at-Line & File Quick-Edit ──────────────────────────────────

    pub fn toggle_preview_edit_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cur_rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        if self.ws_ops.preview_edit_mode {
            self.stash_current_open_file_tab_state(cx);
            self.ws_ops.preview_edit_mode = false;
            self.ws_ops.preview_edit_baseline = None;
            self.ws_ops.preview_save_notice.clear();
        } else {
            let ws = self.active_workspace_dir();
            let saved_buffer = self
                .ws_ops
                .open_file_tabs
                .iter()
                .find(|t| t.rel_path == cur_rel)
                .and_then(|t| t.unsaved_buffer.clone());
            let full = match file_browser::read_workspace_file_full(&ws, &cur_rel, 4 * 1024 * 1024)
            {
                Ok(full) => full,
                Err(err) => {
                    self.ws_ops.preview_save_notice = if self.language == Language::Chinese {
                        format!("无法进入安全编辑（仅保留只读预览）：{err}。请使用外部 IDE 编辑。")
                    } else {
                        format!(
                            "Cannot enter safe edit mode (kept read-only preview): {err}. Use an external IDE."
                        )
                    };
                    self.notify_review(cx);
                    cx.notify();
                    return;
                }
            };
            let initial = saved_buffer.unwrap_or_else(|| full.clone());
            self.ws_ops.preview_edit_baseline = Some(full);
            self.ws_ops.preview_edit_mode = true;
            self.ws_ops.preview_save_notice.clear();
            self.ws_ops
                .preview_edit_input
                .update(cx, |i, cx| i.set_value(initial, window, cx));
        }
        self.notify_review(cx);
        cx.notify();
    }

    pub fn save_preview_file_edit(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        let ws = self.active_workspace_dir();
        let Some(safe) = crate::review::workspace_relative_path(&ws, &rel) else {
            self.ws_ops.preview_save_notice = "Invalid path".into();
            cx.notify();
            return;
        };
        let updated = self.ws_ops.preview_edit_input.read(cx).value().to_string();
        if let Some(baseline) = self.ws_ops.preview_edit_baseline.clone() {
            match file_browser::read_workspace_file_full(&ws, &safe, 4 * 1024 * 1024) {
                Ok(current) if current == baseline => {}
                Ok(_) => {
                    self.ws_ops.preview_save_notice = self
                        .tr(
                            "文件已在外部修改，保存已取消。请重新打开文件后再编辑，避免覆盖磁盘内容。",
                            "File changed on disk; save cancelled to avoid overwriting external edits. Reopen the file before editing.",
                        )
                        .into();
                    self.notify_review(cx);
                    cx.notify();
                    return;
                }
                Err(err) => {
                    self.ws_ops.preview_save_notice = format!("Save conflict check failed: {err}");
                    self.notify_review(cx);
                    cx.notify();
                    return;
                }
            }
        }
        match file_browser::write_workspace_file(&ws, &safe, &updated) {
            Ok(()) => {
                self.ws_ops.pending_dirty_close_tab = None;
                if let Some(tab) = self
                    .ws_ops
                    .open_file_tabs
                    .iter_mut()
                    .find(|t| t.rel_path == rel)
                {
                    tab.unsaved_buffer = None;
                }
                if file_browser::is_tabular_data_path(&rel) {
                    *self.caches.tabular_filter_cache.borrow_mut() = None;
                    self.dev_tools.file_preview_tabular =
                        Some(file_browser::parse_tabular_preview(&rel, &updated, 200));
                }
                if file_browser::is_markdown_path(&rel) {
                    self.dev_tools.file_preview_markdown =
                        Some(file_browser::parse_markdown_preview(&updated));
                }
                if file_browser::is_json_path(&rel) {
                    self.dev_tools.file_preview_json =
                        Some(file_browser::inspect_json_document(&updated));
                }
                if file_browser::is_toml_or_yaml_path(&rel) {
                    self.dev_tools.file_config_inspect =
                        Some(file_browser::inspect_toml_or_yaml(&rel, &updated));
                }
                self.ws_ops.preview_file_content = updated.clone();
                self.ws_ops.preview_edit_baseline = Some(updated);
                self.ws_ops.preview_edit_mode = false;
                self.ws_ops.preview_save_notice = self.tr("已保存修改", "Saved file edits").into();
                if self.review_ui.review_visible {
                    self.refresh_review(cx);
                }
            }
            Err(err) => self.ws_ops.preview_save_notice = format!("Save failed: {err}"),
        }
        self.notify_review(cx);
        cx.notify();
    }

    pub fn revert_preview_file_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ws_ops.preview_edit_mode {
            return;
        };
        if let Some(ref rel) = self.ws_ops.selected_preview_file {
            if let Some(tab) = self
                .ws_ops
                .open_file_tabs
                .iter_mut()
                .find(|t| &t.rel_path == rel)
            {
                tab.unsaved_buffer = None;
            }
        }
        let original = self
            .ws_ops
            .preview_edit_baseline
            .clone()
            .unwrap_or_else(|| self.ws_ops.preview_file_content.clone());
        self.ws_ops
            .preview_edit_input
            .update(cx, |i, cx| i.set_value(original, window, cx));
        self.ws_ops.preview_save_notice =
            self.tr("已还原未保存修改", "Reverted unsaved edits").into();
        self.notify_review(cx);
        cx.notify();
    }

    pub fn open_path_line_in_ide(&mut self, rel_path: String, line: usize, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let full_path = ws.join(&rel_path);
        let target_line = line.max(1);
        if cnx_runtime::open_file_in_external_editor(
            self.preferences.preferred_open_target.as_deref(),
            &full_path,
            Some(target_line),
            Some(1),
        )
        .is_ok()
        {
            return;
        }
        let target = crate::open_external::preferred_ide_target();
        if let Err(err) =
            crate::open_external::open_file_at_line_in(target, &ws, &rel_path, target_line)
        {
            self.review_ui.review_action_notice = err.to_string();
            cx.notify();
        }
    }

    pub fn open_preview_file_in_ide(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        let line = self.ws_ops.preview_line_start.unwrap_or(1);
        self.open_path_line_in_ide(rel, line, cx);
    }

    // ── Local Dev Server Preview & Verify ───────────────────────────────────

    pub fn start_dev_server_from_input(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.dev_preview.inputs.as_ref() else {
            return;
        };
        let cmd = dev.dev_server_cmd_input.read(cx).value().trim().to_string();
        let ws = self.active_workspace_dir();
        match self.dev_preview.dev_server.start(&ws, &cmd) {
            Ok(()) => {
                self.dev_preview.dev_server_notice = format!("Started: {cmd}");
                self.start_dev_server_poller(cx);
            }
            Err(err) => self.dev_preview.dev_server_notice = format!("Start failed: {err}"),
        }
        cx.notify();
    }

    pub fn stop_dev_server_action(&mut self, cx: &mut Context<Self>) {
        self.dev_preview.dev_server.stop();
        self.dev_preview.dev_server_poll_task = None;
        self.dev_preview.dev_server_notice =
            self.tr("开发服务器已停止", "Dev server stopped").into();
        cx.notify();
    }

    pub fn restart_dev_server_action(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.dev_preview.inputs.as_ref() else {
            return;
        };
        let cmd = dev.dev_server_cmd_input.read(cx).value().trim().to_string();
        let ws = self.active_workspace_dir();
        match self.dev_preview.dev_server.restart(&ws, &cmd) {
            Ok(()) => {
                self.dev_preview.dev_server_notice = format!("Restarted: {cmd}");
                self.start_dev_server_poller(cx);
            }
            Err(err) => self.dev_preview.dev_server_notice = format!("Restart failed: {err}"),
        }
        cx.notify();
    }

    pub fn start_dev_server_poller(&mut self, cx: &mut Context<Self>) {
        let dev_server = self.dev_preview.dev_server.clone();
        self.dev_preview.dev_server_poll_task = Some(cx.spawn(async move |this, cx| {
            let mut last_ver = dev_server.version();
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let still_running = dev_server.is_running();
                let ver = dev_server.version();
                if still_running && ver == last_ver {
                    continue;
                }
                last_ver = ver;
                let keep = this
                    .update(cx, |this, cx| {
                        this.notify_review(cx);
                        still_running
                    })
                    .ok()
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    pub fn capture_preview_and_ask_agent(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let snap = self.dev_preview.dev_server.snapshot();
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
        if self.review_ui.review_action_busy {
            return;
        }
        let msg = self
            .review_ui
            .stash_msg_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { crate::review::stash_push(&ws, &msg).await });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(out)) => {
                            this.review_ui
                                .stash_msg_input
                                .update(cx, |i, cx| i.clean(window, cx));
                            this.review_ui.review_action_notice = if out.is_empty() {
                                this.tr("已创建 Stash", "Stashed changes").into()
                            } else {
                                out
                            };
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                        Err(err) => this.review_ui.review_action_notice = err.to_string(),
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

    // ── Clone GitHub Repository Modal ───────────────────────────────────────

    pub fn open_clone_repo_modal(
        &mut self,
        initial_repo: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.project_nav.project_menu_open = false;
        self.overlay_ui.palette_open = false;

        if !self.ws_ops.clone_repo_busy {
            let default_parent = self
                .preferences
                .clone_parent_dir
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .unwrap_or_else(|| {
                    self.workspace_dir
                        .parent()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| self.workspace_dir.clone())
                });
            self.ws_ops.clone_repo_dest_parent = default_parent;
        }

        if let Some(repo) = initial_repo {
            self.ws_ops
                .clone_repo_input
                .update(cx, |i, cx| i.set_value(repo, window, cx));
            self.ws_ops.clone_repo_prefilled_from_clipboard = false;
            self.ws_ops.clone_repo_notice.clear();
            self.ws_ops.clone_repo_error = false;
        } else if !self.ws_ops.clone_repo_busy
            && self
                .ws_ops
                .clone_repo_input
                .read(cx)
                .value()
                .trim()
                .is_empty()
        {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                if let Some((detected_url, _)) = crate::github::detect_github_clone_url(&text) {
                    self.ws_ops
                        .clone_repo_input
                        .update(cx, |i, cx| i.set_value(detected_url, window, cx));
                    self.ws_ops.clone_repo_prefilled_from_clipboard = true;
                    self.ws_ops.clone_repo_notice.clear();
                    self.ws_ops.clone_repo_error = false;
                }
            }
        }

        self.ws_ops.clone_repo_open = true;
        self.ws_ops
            .clone_repo_input
            .update(cx, |i, cx| i.focus(window, cx));
        cx.notify();
    }

    pub fn close_clone_repo_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ws_ops.clone_repo_open = false;
        self.ws_ops.clone_repo_prefilled_from_clipboard = false;
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub fn pick_clone_repo_dest_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ws_ops.clone_repo_selecting_dir || self.ws_ops.clone_repo_busy {
            return;
        }
        self.ws_ops.clone_repo_selecting_dir = true;
        cx.notify();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                self.tr("选择克隆保存目录", "Select clone destination folder")
                    .into(),
            ),
        });
        let win = window.window_handle();
        self.ws_ops.clone_repo_dir_task = Some(cx.spawn(async move |this, cx| {
            let picked = receiver
                .await
                .ok()
                .and_then(|res| res.ok())
                .flatten()
                .and_then(|paths| paths.into_iter().next())
                .filter(|p| p.is_dir());
            let _ = cx.update_window(win, |_, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.ws_ops.clone_repo_selecting_dir = false;
                    if let Some(dir) = picked {
                        this.ws_ops.clone_repo_dest_parent = dir.clone();
                        this.preferences.clone_parent_dir = Some(dir.display().to_string());
                        this.schedule_save(cx);
                    }
                    cx.notify();
                });
            });
        }));
    }

    pub fn clone_github_repo_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ws_ops.clone_repo_busy {
            return;
        }
        let repo_input = self
            .ws_ops
            .clone_repo_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if repo_input.is_empty() {
            return;
        }
        if let Err(err) = crate::github::normalize_github_clone_url(&repo_input) {
            self.ws_ops.clone_repo_error = true;
            self.ws_ops.clone_repo_notice = err.to_string();
            cx.notify();
            return;
        }
        let dest_parent = if self.ws_ops.clone_repo_dest_parent.as_os_str().is_empty() {
            self.workspace_dir
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| self.workspace_dir.clone())
        } else {
            self.ws_ops.clone_repo_dest_parent.clone()
        };
        self.preferences.clone_parent_dir = Some(dest_parent.display().to_string());
        self.schedule_save(cx);

        let proxy = self.preferences.proxy.clone();
        self.ws_ops.clone_repo_busy = true;
        self.ws_ops.clone_repo_error = false;
        self.ws_ops.clone_repo_prefilled_from_clipboard = false;
        self.ws_ops.clone_repo_notice = self
            .tr(
                "正在克隆仓库（应用 Proxy/镜像）...",
                "Cloning repository (with proxy)...",
            )
            .into();
        let worker = self.runtime.spawn_blocking(move || {
            crate::github::clone_github_repo_with_proxy(&repo_input, &dest_parent, &proxy)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.ws_ops.clone_repo_busy = false;
                    match res {
                        Ok(Ok(cloned_dir)) => {
                            this.ws_ops
                                .clone_repo_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.ws_ops.clone_repo_notice.clear();
                            this.ws_ops.clone_repo_error = false;
                            this.ws_ops.clone_repo_open = false;
                            this.status_message = match this.language {
                                Language::Chinese => {
                                    format!("已克隆并打开：{}", cloned_dir.display())
                                }
                                Language::English => {
                                    format!("Cloned and opened: {}", cloned_dir.display())
                                }
                            };
                            this.open_project_thread(cloned_dir, None, true, false, cx);
                        }
                        Ok(Err(err)) => {
                            this.ws_ops.clone_repo_error = true;
                            this.ws_ops.clone_repo_notice = match this.language {
                                Language::Chinese => format!("克隆失败：{err}"),
                                Language::English => format!("Clone failed: {err}"),
                            };
                            if !this.ws_ops.clone_repo_open {
                                this.run_error = Some(this.ws_ops.clone_repo_notice.clone());
                            }
                        }
                        Err(err) => {
                            this.ws_ops.clone_repo_error = true;
                            this.ws_ops.clone_repo_notice = match this.language {
                                Language::Chinese => format!("克隆出错：{err}"),
                                Language::English => format!("Clone error: {err}"),
                            };
                            if !this.ws_ops.clone_repo_open {
                                this.run_error = Some(this.ws_ops.clone_repo_notice.clone());
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    // ── Direct SSH / Docker DevContainer Bridge (Global + Per-Project) ──────

    pub(crate) fn effective_direct_remote(&self) -> &cnx_runtime::DirectRemoteConfig {
        self.project_overrides
            .direct_remote_override
            .as_ref()
            .unwrap_or(&self.preferences.direct_remote)
    }

    pub(crate) fn effective_direct_remote_mut(&mut self) -> &mut cnx_runtime::DirectRemoteConfig {
        if let Some(ref mut ovr) = self.project_overrides.direct_remote_override {
            ovr
        } else {
            &mut self.preferences.direct_remote
        }
    }

    pub(crate) fn toggle_project_direct_remote_scope(&mut self, cx: &mut Context<Self>) {
        if self.project_overrides.direct_remote_override.is_some() {
            self.project_overrides.direct_remote_override = None;
            self.sync_remote.direct_remote_notice = self
                .tr(
                    "已切回全局默认远程配置",
                    "Switched back to global remote config",
                )
                .into();
        } else {
            self.project_overrides.direct_remote_override =
                Some(self.preferences.direct_remote.clone());
            self.sync_remote.direct_remote_notice = self
                .tr(
                    "已为此项目启用独立 SSH / DevContainer 远程绑定",
                    "Enabled per-project SSH / DevContainer remote binding",
                )
                .into();
        }
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn bind_active_project_ssh_host(
        &mut self,
        host_spec: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut cfg = self.effective_direct_remote().clone();
        match host_spec {
            Some(spec) => {
                cfg.enabled = true;
                cfg.mode = cnx_runtime::DirectRemoteMode::Ssh;
                if let Some(entry) = self
                    .sync_remote
                    .ssh_discovered_hosts
                    .iter()
                    .find(|e| e.target_spec() == spec || e.alias == spec)
                {
                    cfg.target = entry.target_spec();
                    if let Some(port) = entry.port {
                        cfg.ssh_port = port;
                    }
                    if let Some(ref key) = entry.identity_file {
                        cfg.identity_file = key.clone();
                    }
                } else {
                    cfg.target = spec;
                }
                self.status_message = if self.language == Language::Chinese {
                    format!("当前项目已绑定 SSH 远程主机：{}", cfg.target)
                } else {
                    format!("Bound active project to SSH host: {}", cfg.target)
                };
            }
            None => {
                cfg.enabled = false;
                self.status_message = self
                    .tr(
                        "当前项目已绑定为本地执行 (Local)",
                        "Bound active project to Local execution",
                    )
                    .into();
            }
        }
        self.project_overrides.direct_remote_override = Some(cfg);
        self.schedule_save(cx);
        self.notify_sidebar(cx);
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn handoff_thread_local_ssh_action(&mut self, cx: &mut Context<Self>) {
        let mut cfg = self.effective_direct_remote().clone();
        if !cfg.enabled {
            if cfg.target.trim().is_empty() {
                if let Some(first) = self.sync_remote.ssh_discovered_hosts.first() {
                    cfg.mode = cnx_runtime::DirectRemoteMode::Ssh;
                    cfg.target = first.target_spec();
                    if let Some(port) = first.port {
                        cfg.ssh_port = port;
                    }
                    if let Some(ref key) = first.identity_file {
                        cfg.identity_file = key.clone();
                    }
                } else {
                    self.settings_ui.show_settings = true;
                    self.settings_ui.settings_section =
                        crate::ui_primitives::SettingsSection::AgentConfig;
                    self.status_message = self
                        .tr(
                            "请先配置 SSH 目标主机以启用本地 ⇄ SSH 无缝移交",
                            "Configure an SSH host first to hand off between Local and SSH",
                        )
                        .into();
                    cx.notify();
                    return;
                }
            }
            cfg.enabled = true;
            self.status_message = if self.language == Language::Chinese {
                format!(
                    "已将当前项目会话无缝移交至 {} ({}) · 共享 Git 仓库上下文",
                    cfg.mode.label(),
                    cfg.target
                )
            } else {
                format!(
                    "Handed off session to {} ({}) with shared Git context",
                    cfg.mode.label(),
                    cfg.target
                )
            };
        } else {
            let prev_target = cfg.target.clone();
            cfg.enabled = false;
            self.status_message = if self.language == Language::Chinese {
                format!("已将当前项目会话从远程 ({prev_target}) 无缝切回本地工作区执行")
            } else {
                format!("Handed off session from remote ({prev_target}) back to Local workspace")
            };
        }
        self.project_overrides.direct_remote_override = Some(cfg);
        self.schedule_save(cx);
        self.notify_sidebar(cx);
        self.notify_composer(cx);
        cx.notify();
    }

    pub fn toggle_direct_remote_enabled(&mut self, cx: &mut Context<Self>) {
        let next = !self.effective_direct_remote().enabled;
        self.effective_direct_remote_mut().enabled = next;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_direct_remote_mode(&mut self, cx: &mut Context<Self>) {
        let next = match self.effective_direct_remote().mode {
            cnx_runtime::DirectRemoteMode::Ssh => cnx_runtime::DirectRemoteMode::DockerExec,
            cnx_runtime::DirectRemoteMode::DockerExec => cnx_runtime::DirectRemoteMode::Ssh,
        };
        self.effective_direct_remote_mut().mode = next;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn save_direct_remote_settings(&mut self, cx: &mut Context<Self>) {
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let target = sr
            .direct_remote_target_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let remote_workdir = sr
            .direct_remote_dir_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let parsed_port = sr
            .direct_remote_port_input
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .ok();
        let identity_file = sr
            .direct_remote_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let dst = self.effective_direct_remote_mut();
        dst.target = target;
        dst.remote_workdir = remote_workdir;
        if let Some(port) = parsed_port {
            dst.ssh_port = port;
        }
        dst.identity_file = identity_file;
        self.schedule_save(cx);
        self.sync_remote.direct_remote_notice = self
            .tr(
                "SSH / DevContainer 直连配置已保存",
                "Saved direct SSH / Container config",
            )
            .into();
        cx.notify();
    }

    pub fn test_direct_remote_action(&mut self, cx: &mut Context<Self>) {
        self.save_direct_remote_settings(cx);
        if self.sync_remote.direct_remote_busy {
            return;
        }
        let cfg = self.effective_direct_remote().clone();
        self.sync_remote.direct_remote_busy = true;
        self.sync_remote.direct_remote_notice = self
            .tr(
                "正在测试 SSH / 容器连通性...",
                "Testing SSH / container connection...",
            )
            .into();
        let worker = self.runtime.spawn(async move {
            cnx_runtime::ssh_bridge::test_direct_remote_connection(&cfg).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.direct_remote_busy = false;
                match res {
                    Ok(Ok(out)) => {
                        this.sync_remote.direct_remote_notice = format!("Connected: {out}");
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.direct_remote_notice = format!("Connection failed: {err}");
                    }
                    Err(err) => {
                        this.sync_remote.direct_remote_notice = format!("Test error: {err}")
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Side-Chat (Multi-Tab Persistent Threads) ─────────────────────────────

    pub(crate) fn ensure_side_chat_threads_ready(&mut self) {
        if self.preferences.side_chat_threads.is_empty() {
            let id = desktop_state::new_id();
            let title = if self.language == Language::Chinese {
                "问答 1".to_string()
            } else {
                "Side 1".to_string()
            };
            self.preferences
                .side_chat_threads
                .push(desktop_state::SideChatThread {
                    id: id.clone(),
                    title,
                    parent_session_id: Some(self.session.id.clone()),
                    messages: self.aux_ui.side_chat_messages.clone(),
                    draft: String::new(),
                    updated_at: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0),
                });
            self.aux_ui.active_side_chat_id = Some(id);
            return;
        }
        let valid_active = self.aux_ui.active_side_chat_id.as_ref().is_some_and(|aid| {
            self.preferences
                .side_chat_threads
                .iter()
                .any(|t| &t.id == aid)
        });
        if !valid_active {
            if let Some(first) = self.preferences.side_chat_threads.first() {
                self.aux_ui.active_side_chat_id = Some(first.id.clone());
                self.aux_ui.side_chat_messages = first.messages.clone();
            }
        }
    }

    fn sync_active_side_chat_to_store(&mut self, draft_override: Option<String>) {
        self.ensure_side_chat_threads_ready();
        let Some(active_id) = self.aux_ui.active_side_chat_id.clone() else {
            return;
        };
        if let Some(tab) = self
            .preferences
            .side_chat_threads
            .iter_mut()
            .find(|t| t.id == active_id)
        {
            tab.messages = self.aux_ui.side_chat_messages.clone();
            if let Some(d) = draft_override {
                tab.draft = d;
            }
            if let Some(first_user) = tab
                .messages
                .iter()
                .find(|m| m.role == cnx_runtime::Role::User && !m.content.trim().is_empty())
            {
                let derived: String = first_user.content.trim().chars().take(16).collect();
                if !derived.is_empty() {
                    tab.title = derived;
                }
            }
            tab.updated_at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
        }
        self.persist_active_session();
    }

    pub fn create_new_side_chat_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur_draft = self.aux_ui.side_chat_input.read(cx).value().to_string();
        self.sync_active_side_chat_to_store(Some(cur_draft));
        let next_idx = self.preferences.side_chat_threads.len() + 1;
        let id = desktop_state::new_id();
        let title = if self.language == Language::Chinese {
            format!("问答 {next_idx}")
        } else {
            format!("Side {next_idx}")
        };
        self.preferences
            .side_chat_threads
            .push(desktop_state::SideChatThread {
                id: id.clone(),
                title,
                parent_session_id: Some(self.session.id.clone()),
                messages: Vec::new(),
                draft: String::new(),
                updated_at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            });
        self.aux_ui.active_side_chat_id = Some(id);
        self.aux_ui.side_chat_messages.clear();
        self.aux_ui.side_chat_error = None;
        self.aux_ui
            .side_chat_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.persist_active_session();
        cx.notify();
    }

    pub fn select_side_chat_tab(
        &mut self,
        tab_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.aux_ui.active_side_chat_id.as_deref() == Some(tab_id.as_str()) {
            return;
        }
        let cur_draft = self.aux_ui.side_chat_input.read(cx).value().to_string();
        self.sync_active_side_chat_to_store(Some(cur_draft));
        if let Some(target) = self
            .preferences
            .side_chat_threads
            .iter()
            .find(|t| t.id == tab_id)
            .cloned()
        {
            self.aux_ui.active_side_chat_id = Some(target.id);
            self.aux_ui.side_chat_messages = target.messages;
            self.aux_ui.side_chat_error = None;
            let next_draft = target.draft;
            self.aux_ui
                .side_chat_input
                .update(cx, |i, cx| i.set_value(next_draft, window, cx));
            cx.notify();
        }
    }

    pub fn close_side_chat_tab(
        &mut self,
        tab_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preferences
            .side_chat_threads
            .retain(|t| t.id != tab_id);
        if self.preferences.side_chat_threads.is_empty() {
            self.aux_ui.side_chat_messages.clear();
            self.aux_ui.active_side_chat_id = None;
            self.ensure_side_chat_threads_ready();
            self.aux_ui
                .side_chat_input
                .update(cx, |i, cx| i.clean(window, cx));
        } else if self.aux_ui.active_side_chat_id.as_deref() == Some(tab_id.as_str()) {
            if let Some(last) = self.preferences.side_chat_threads.last().cloned() {
                self.aux_ui.active_side_chat_id = Some(last.id);
                self.aux_ui.side_chat_messages = last.messages;
                let next_draft = last.draft;
                self.aux_ui
                    .side_chat_input
                    .update(cx, |i, cx| i.set_value(next_draft, window, cx));
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn toggle_side_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.aux_ui.side_chat_open = !self.aux_ui.side_chat_open;
        if self.aux_ui.side_chat_open {
            self.ensure_side_chat_threads_ready();
            if let Some(aid) = self.aux_ui.active_side_chat_id.as_ref() {
                if let Some(tab) = self
                    .preferences
                    .side_chat_threads
                    .iter()
                    .find(|t| &t.id == aid)
                    .cloned()
                {
                    self.aux_ui.side_chat_messages = tab.messages;
                    if !tab.draft.is_empty() {
                        self.aux_ui
                            .side_chat_input
                            .update(cx, |i, cx| i.set_value(tab.draft, window, cx));
                    }
                }
            }
            let input_focus = self.aux_ui.side_chat_input.read(cx).focus_handle(cx);
            input_focus.focus(window, cx);
        } else {
            let cur_draft = self.aux_ui.side_chat_input.read(cx).value().to_string();
            self.sync_active_side_chat_to_store(Some(cur_draft));
        }
        cx.notify();
    }

    pub fn clear_side_chat(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.side_chat_task = None;
        self.aux_ui.side_chat_busy = false;
        self.aux_ui.side_chat_error = None;
        self.aux_ui.side_chat_messages.clear();
        self.sync_active_side_chat_to_store(Some(String::new()));
        cx.notify();
    }

    pub fn insert_side_chat_into_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self
            .aux_ui
            .side_chat_messages
            .iter()
            .rev()
            .find(|m| m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty())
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

    pub(super) fn resolve_oneshot_model_config(
        &self,
        override_model: Option<&str>,
        temperature: f32,
    ) -> (cnx_runtime::ModelConfig, Vec<(String, String)>) {
        let creds = cnx_runtime::auth::CredentialStore::new(
            cnx_runtime::auth::CredentialStore::default_path(),
        );
        let env_fallback = self.legacy_fallback.as_ref();
        let preferred_model = self.effective_model_id();
        let target = override_model
            .filter(|m| !m.trim().is_empty())
            .and_then(|m| {
                self.provider_ui
                    .provider_registry
                    .resolve_target(m.trim(), &creds, env_fallback)
            })
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .active_model()
                    .and_then(|active| {
                        self.provider_ui.provider_registry.resolve_target(
                            &active.key,
                            &creds,
                            env_fallback,
                        )
                    })
            })
            .or_else(|| {
                self.provider_ui.provider_registry.resolve_target(
                    &preferred_model,
                    &creds,
                    env_fallback,
                )
            });

        match target {
            Some(resolved) => {
                let mut headers = Vec::new();
                if let Some(acct_hdr) = resolved.account_id_header {
                    headers.push(("chatgpt-account-id".to_string(), acct_hdr));
                }
                (
                    cnx_runtime::ModelConfig {
                        provider: resolved.wire_api.as_provider_tag().into(),
                        model: resolved.model_id,
                        api_base: Some(resolved.base_url),
                        api_key: resolved.bearer_token,
                        temperature,
                        max_tokens: Some(4096),
                    },
                    headers,
                )
            }
            None => (
                cnx_runtime::ModelConfig {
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
        if self.aux_ui.side_chat_busy {
            return;
        }
        self.ensure_side_chat_threads_ready();
        let question = self
            .aux_ui
            .side_chat_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if question.is_empty() {
            return;
        }
        let origin_tab_id = self.aux_ui.active_side_chat_id.clone();
        self.aux_ui
            .side_chat_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.aux_ui.side_chat_error = None;
        self.aux_ui
            .side_chat_messages
            .push(cnx_runtime::Message::user(question));
        self.sync_active_side_chat_to_store(Some(String::new()));
        self.aux_ui.side_chat_busy = true;

        let (model, extra_headers) = self.resolve_oneshot_model_config(None, 0.2);

        let mut req_messages = Vec::with_capacity(self.aux_ui.side_chat_messages.len() + 1);
        req_messages.push(cnx_runtime::Message::system(format!(
            "You are a concise side-chat coding assistant helping in workspace `{}`. Answer directly without assuming tool execution.",
            self.active_workspace_dir().display()
        )));
        req_messages.extend(self.aux_ui.side_chat_messages.iter().cloned());

        let streaming_msg = cnx_runtime::Message::assistant("");
        let streaming_msg_id = streaming_msg.id.clone();
        self.aux_ui.side_chat_messages.push(streaming_msg.clone());
        self.sync_active_side_chat_to_store(None);

        let client = cnx_runtime::LlmClient::new().with_extra_headers(extra_headers);
        let live_buf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let live_buf_writer = std::sync::Arc::clone(&live_buf);
        let worker = self.runtime.spawn(async move {
            let (tx, mut rx) = tokio::sync::mpsc::channel(128);
            let drain = tokio::spawn(async move {
                while let Some(ev) = rx.recv().await {
                    if let cnx_runtime::AgentEvent::TextDelta(chunk) = ev {
                        if let Ok(mut g) = live_buf_writer.lock() {
                            g.push_str(&chunk);
                        }
                    }
                }
            });
            let res = client.stream_chat(&model, &req_messages, None, tx).await;
            let _ = drain.await;
            res
        });

        self.aux_ui.side_chat_task = Some(cx.spawn(async move |this, cx| {
            let mut last_rendered_len = 0usize;
            while !worker.is_finished() {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
                let snapshot = live_buf.lock().ok().map(|g| g.clone()).unwrap_or_default();
                if snapshot.len() > last_rendered_len {
                    last_rendered_len = snapshot.len();
                    let mid = streaming_msg_id.clone();
                    let tid_opt = origin_tab_id.clone();
                    let _ = this.update(cx, |this, cx| {
                        if this.aux_ui.active_side_chat_id == tid_opt {
                            if let Some(m) = this
                                .aux_ui
                                .side_chat_messages
                                .iter_mut()
                                .rev()
                                .find(|m| m.id == mid)
                            {
                                m.content = snapshot.clone();
                            }
                        }
                        if let Some(ref tid) = tid_opt {
                            if let Some(tab) = this
                                .preferences
                                .side_chat_threads
                                .iter_mut()
                                .find(|t| &t.id == tid)
                            {
                                if let Some(m) = tab.messages.iter_mut().rev().find(|m| m.id == mid)
                                {
                                    m.content = snapshot;
                                }
                            }
                        }
                        cx.notify();
                    });
                }
            }
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.aux_ui.side_chat_busy = false;
                this.aux_ui.side_chat_task = None;
                match res {
                    Ok(Ok(reply)) => {
                        if this.aux_ui.active_side_chat_id == origin_tab_id {
                            if let Some(m) = this
                                .aux_ui
                                .side_chat_messages
                                .iter_mut()
                                .rev()
                                .find(|m| m.id == streaming_msg_id)
                            {
                                m.content = reply.content;
                            } else {
                                this.aux_ui.side_chat_messages.push(reply);
                            }
                            this.sync_active_side_chat_to_store(None);
                        } else if let Some(ref tid) = origin_tab_id {
                            if let Some(tab) = this
                                .preferences
                                .side_chat_threads
                                .iter_mut()
                                .find(|t| &t.id == tid)
                            {
                                if let Some(m) = tab
                                    .messages
                                    .iter_mut()
                                    .rev()
                                    .find(|m| m.id == streaming_msg_id)
                                {
                                    m.content = reply.content;
                                } else {
                                    tab.messages.push(reply);
                                }
                            }
                            this.persist_active_session();
                        }
                    }
                    Ok(Err(err)) => {
                        this.aux_ui
                            .side_chat_messages
                            .retain(|m| m.id != streaming_msg_id || !m.content.is_empty());
                        this.aux_ui.side_chat_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.aux_ui
                            .side_chat_messages
                            .retain(|m| m.id != streaming_msg_id || !m.content.is_empty());
                        this.aux_ui.side_chat_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    // ── Terminal Saved Actions ───────────────────────────────────────────────

    pub fn save_terminal_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self
            .terminal_ui
            .terminal_action_label_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let command = self
            .terminal_ui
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
        self.terminal_ui
            .terminal_action_label_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.terminal_ui
            .terminal_action_cmd_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.terminal_ui.terminal_action_editor_open = false;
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
        self.terminal_ui.terminal_visible = true;
        self.pty_manager.show_agent_logs = false;
        let cwd = self.active_workspace_dir();
        if let Ok(tab) = self.pty_manager.ensure_tab(&cwd) {
            let _ = tab.write_line(&command);
            self.start_pty_poller(cx);
        }
        cx.notify();
    }

    pub fn run_code_block_in_terminal(
        &mut self,
        code: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(finding) = cnx_runtime::analyze_command_safety(trimmed) {
            if matches!(
                finding.level,
                cnx_runtime::CommandRiskLevel::High | cnx_runtime::CommandRiskLevel::Critical
            ) {
                self.terminal_ui.terminal_visible = true;
                self.pty_manager.show_agent_logs = false;
                let single_line = trimmed.replace('\n', " && ");
                self.terminal_ui.terminal_input.update(cx, |inp, cx| {
                    inp.set_value(single_line, window, cx);
                });
                self.status_message = if self.language == Language::Chinese {
                    format!(
                        "[安全提示] 检测到高风险命令（{}），已填入终端输入框待您确认后再执行。",
                        finding.reason
                    )
                } else {
                    format!(
                        "[Safety Guard] High-risk command ({}); placed in terminal input without auto-running.",
                        finding.reason
                    )
                };
                cx.notify();
                return;
            }
        }
        self.run_saved_terminal_action(trimmed.to_string(), cx);
    }

    pub fn open_code_block_file(&mut self, rel_path: String, cx: &mut Context<Self>) {
        self.open_file_preview(rel_path, cx);
    }

    pub fn clear_preview_runtime_errors(&mut self, cx: &mut Context<Self>) {
        self.dev_preview.preview_console_errors.clear();
        self.dev_preview.preview_failed_requests.clear();
        self.sync_remote.browser_cdp_notice.clear();
        self.notify_review(cx);
        cx.notify();
    }

    pub fn send_preview_errors_to_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut lines = Vec::new();
        let url = self
            .dev_preview
            .inputs
            .as_ref()
            .map(|d| d.preview_url_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if !url.is_empty() {
            lines.push(format!("Preview URL: {url}"));
        }
        for err in &self.dev_preview.preview_console_errors {
            lines.push(format!("[console] {err}"));
        }
        for req in &self.dev_preview.preview_failed_requests {
            lines.push(format!("[http] {req}"));
        }
        if lines.is_empty() {
            return;
        }
        let header = self.tr(
            "请排查并修复以下 Preview 页面运行时报错：",
            "Please diagnose and fix these Preview runtime errors:",
        );
        let prompt = format!("{header}\n- {}", lines.join("\n- "));
        let existing = self.input_state.read(cx).value().to_string();
        let composed = if existing.trim().is_empty() {
            prompt
        } else {
            format!("{}\n\n{}", existing.trim_end(), prompt)
        };
        self.input_state.update(cx, |inp, cx| {
            inp.replace_all(composed.clone(), window, cx);
            let end = composed.len();
            inp.set_selected_range(end..end, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    // ── Review Multi-File Overview & Fold All ────────────────────────────────

    pub fn toggle_review_all_files_mode(&mut self, cx: &mut Context<Self>) {
        self.review_ui.review_all_files_mode = !self.review_ui.review_all_files_mode;
        if self.review_ui.review_all_files_mode {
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
            use tokio::io::AsyncReadExt;
            const MAX_ALL_REVIEW_DIFF_BYTES: usize = 8 * 1024 * 1024;
            let branch_base = if mode == review::ReviewMode::Branch {
                review::branch_diff_base(&ws).await
            } else {
                None
            };
            let mut cmd = tokio::process::Command::new("git");
            cnx_protocol::hide_tokio_console_window(&mut cmd);
            cmd.arg("-c")
                .arg("core.quotePath=false")
                .arg("diff")
                .arg("--no-ext-diff")
                .arg("--no-textconv")
                .arg("--no-color");
            if mode == review::ReviewMode::Staged {
                cmd.arg("--cached");
            } else if mode == review::ReviewMode::Branch {
                cmd.arg(branch_base.as_deref().unwrap_or("HEAD~1..HEAD"));
            }
            cmd.arg("--")
                .args(&files)
                .current_dir(&ws)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true);

            let raw_bytes = tokio::time::timeout(std::time::Duration::from_secs(15), async {
                let mut child = cmd.spawn().ok()?;
                let mut stdout = child.stdout.take()?;
                let mut bytes = Vec::with_capacity(64 * 1024);
                let mut buf = [0u8; 8192];
                let mut truncated = false;
                loop {
                    let n = stdout.read(&mut buf).await.ok()?;
                    if n == 0 {
                        break;
                    }
                    let remaining = MAX_ALL_REVIEW_DIFF_BYTES.saturating_sub(bytes.len());
                    if remaining == 0 {
                        truncated = true;
                        break;
                    }
                    let keep = n.min(remaining);
                    bytes.extend_from_slice(&buf[..keep]);
                    if keep < n {
                        truncated = true;
                        break;
                    }
                }
                if !truncated {
                    let status = child.wait().await.ok()?;
                    if !status.success() {
                        return None;
                    }
                }
                Some(bytes)
            })
            .await
            .ok()
            .flatten()
            .unwrap_or_default();

            let raw_text = String::from_utf8_lossy(&raw_bytes);
            let mut out = HashMap::new();
            let mut cur_buf = String::new();
            let mut cur_a: Option<String> = None;
            let mut cur_b: Option<String> = None;
            let mut cur_rename: Option<String> = None;
            let mut cur_fallback: Option<String> = None;

            let flush = |out: &mut HashMap<String, Vec<review::DiffHunk>>,
                         buf: &mut String,
                         a: &mut Option<String>,
                         b: &mut Option<String>,
                         ren: &mut Option<String>,
                         fb: &mut Option<String>| {
                if buf.is_empty() {
                    return;
                }
                if let Some(path) = ren
                    .take()
                    .or_else(|| b.take())
                    .or_else(|| a.take())
                    .or_else(|| fb.take())
                {
                    out.insert(path, review::parse_unified_diff(buf));
                }
                buf.clear();
                *a = None;
                *b = None;
                *ren = None;
                *fb = None;
            };

            for line in raw_text.lines() {
                if let Some(after) = line.strip_prefix("diff --git ") {
                    flush(
                        &mut out,
                        &mut cur_buf,
                        &mut cur_a,
                        &mut cur_b,
                        &mut cur_rename,
                        &mut cur_fallback,
                    );
                    cur_fallback = files
                        .iter()
                        .find(|req| after == format!("a/{req} b/{req}"))
                        .cloned()
                        .or_else(|| {
                            after
                                .split_whitespace()
                                .nth(1)
                                .map(|p| p.strip_prefix("b/").unwrap_or(p).to_string())
                        });
                } else if let Some(p) = line.strip_prefix("+++ b/") {
                    cur_b = Some(p.to_string());
                } else if let Some(p) = line.strip_prefix("--- a/") {
                    cur_a = Some(p.to_string());
                } else if let Some(p) = line.strip_prefix("rename to ") {
                    cur_rename = Some(p.to_string());
                }
                cur_buf.push_str(line);
                cur_buf.push('\n');
            }
            flush(
                &mut out,
                &mut cur_buf,
                &mut cur_a,
                &mut cur_b,
                &mut cur_rename,
                &mut cur_fallback,
            );
            out
        });
        cx.spawn(async move |this, cx| {
            if let Ok(map) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_all_diffs = map;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn sync_default_collapsed_test_files(&mut self) {
        self.review_ui
            .review_collapsed_files
            .retain(|f| self.review.files.iter().any(|cur| cur == f));
        self.review_ui
            .review_manually_expanded_files
            .retain(|f| self.review.files.iter().any(|cur| cur == f));
        if self.preferences.collapse_test_files_by_default {
            for f in &self.review.files {
                if review::is_test_file_path(f)
                    && !self.review_ui.review_manually_expanded_files.contains(f)
                {
                    self.review_ui.review_collapsed_files.insert(f.clone());
                }
            }
        }
    }

    pub fn toggle_collapse_test_files_by_default_action(&mut self, cx: &mut Context<Self>) {
        self.preferences.collapse_test_files_by_default =
            !self.preferences.collapse_test_files_by_default;
        self.review_ui.review_manually_expanded_files.clear();
        if self.preferences.collapse_test_files_by_default {
            for f in &self.review.files {
                if review::is_test_file_path(f) {
                    self.review_ui.review_collapsed_files.insert(f.clone());
                }
            }
        } else {
            self.review_ui
                .review_collapsed_files
                .retain(|f| !review::is_test_file_path(f));
        }
        self.persist_active_session();
        self.notify_review(cx);
    }

    pub fn expand_all_review_files(&mut self, cx: &mut Context<Self>) {
        self.review_ui.review_collapsed_files.clear();
        for f in &self.review.files {
            self.review_ui
                .review_manually_expanded_files
                .insert(f.clone());
        }
        if !self.review_ui.review_all_files_mode && self.review.files.len() > 1 {
            self.review_ui.review_all_files_mode = true;
            self.load_all_review_diffs(cx);
        }
        cx.notify();
    }

    pub fn collapse_all_review_files(&mut self, cx: &mut Context<Self>) {
        self.review_ui.review_manually_expanded_files.clear();
        for f in &self.review.files {
            self.review_ui.review_collapsed_files.insert(f.clone());
        }
        if !self.review_ui.review_all_files_mode && self.review.files.len() > 1 {
            self.review_ui.review_all_files_mode = true;
            self.load_all_review_diffs(cx);
        }
        cx.notify();
    }

    pub fn toggle_review_file_collapsed(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.review_ui.review_collapsed_files.remove(path) {
            self.review_ui
                .review_manually_expanded_files
                .insert(path.to_string());
        } else {
            self.review_ui.review_manually_expanded_files.remove(path);
            self.review_ui
                .review_collapsed_files
                .insert(path.to_string());
        }
        cx.notify();
    }

    // ── Record Session -> SKILL.md ───────────────────────────────────────────

    pub fn save_session_as_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_skill_prompt_inputs(window, cx);
        let Some(sp) = self.skill_prompt.inputs.as_ref() else {
            return;
        };
        let name = sp
            .skill_record_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let desc = sp
            .skill_record_desc_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            self.skill_prompt.skill_record_notice =
                self.t().skills_notice_record_name_required.into();
            cx.notify();
            return;
        }
        let steps = cnx_runtime::extract_steps_from_session(&self.session);
        let recording = cnx_runtime::SkillRecording {
            name,
            description: desc,
            steps,
        };
        let ws = self.active_workspace_dir();
        match cnx_runtime::save_recorded_skill(&ws, &recording) {
            Ok(path) => {
                self.rebuild_skill_registry();
                if let Some(sp) = self.skill_prompt.inputs.as_ref() {
                    let (n_in, d_in) = (
                        sp.skill_record_name_input.clone(),
                        sp.skill_record_desc_input.clone(),
                    );
                    n_in.update(cx, |i, cx| i.clean(window, cx));
                    d_in.update(cx, |i, cx| i.clean(window, cx));
                }
                self.skill_prompt.skill_record_open = false;
                self.skill_prompt.skill_record_notice = format!(
                    "{}{}",
                    self.t().skills_notice_saved_md_prefix,
                    path.display()
                );
            }
            Err(err) => {
                self.skill_prompt.skill_record_notice = err.to_string();
            }
        }
        cx.notify();
    }

    // ── MCP Catalog & GitHub Community Registry ──────────────────────────────

    pub fn install_mcp_catalog_entry(
        &mut self,
        entry: cnx_runtime::mcp::McpCatalogEntry,
        cx: &mut Context<Self>,
    ) {
        self.sync_remote.mcp_registry_notice = format!(
            "{}: {}",
            self.tr("正在挂载 MCP", "Mounting MCP"),
            entry.config.name
        );
        self.mount_mcp_preset(entry.config, cx);
    }

    pub fn search_github_mcp_registry(&mut self, cx: &mut Context<Self>) {
        if self.sync_remote.mcp_registry_loading {
            return;
        }
        let query = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|sr| {
                sr.mcp_registry_search_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_string()
            })
            .unwrap_or_default();
        let proxy = self.preferences.proxy.clone();
        self.sync_remote.mcp_registry_loading = true;
        self.sync_remote.mcp_registry_notice = self
            .tr(
                "正在搜索 GitHub 开源 MCP 仓库…",
                "Searching GitHub MCP registry…",
            )
            .into();
        let worker = self.runtime.spawn(async move {
            cnx_runtime::mcp::fetch_github_mcp_registry(&proxy, &query).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.mcp_registry_loading = false;
                match res {
                    Ok(Ok(items)) => {
                        this.sync_remote.mcp_registry_notice =
                            format!("Found {} repositories", items.len());
                        this.sync_remote.mcp_registry_results = items;
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.mcp_registry_notice = format!("Search failed: {err}");
                    }
                    Err(err) => {
                        this.sync_remote.mcp_registry_notice = format!("Search error: {err}");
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
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let url = sr.browser_cdp_url_input.read(cx).value().trim().to_string();
        self.preferences.browser_cdp_url = url.clone();
        self.schedule_save(cx);
        self.sync_remote.browser_cdp_notice = if url.is_empty() {
            self.tr(
                "已清除默认 CDP 地址（浏览器工具将自动启动新窗口）",
                "Cleared CDP URL (spawns standalone browser)",
            )
            .into()
        } else {
            format!("Saved default Chrome CDP: {url}")
        };
        cx.notify();
    }

    pub fn test_chrome_cdp_bridge(&mut self, cx: &mut Context<Self>) {
        let url = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|sr| sr.browser_cdp_url_input.read(cx).value().trim().to_string())
            .unwrap_or_else(|| self.preferences.browser_cdp_url.trim().to_string());
        let target = if url.is_empty() {
            "http://127.0.0.1:9222".to_string()
        } else {
            url
        };
        self.sync_remote.browser_cdp_notice = self
            .tr("正在探测 Chrome CDP…", "Probing Chrome CDP…")
            .into();
        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::probe_chrome_cdp(&target).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(probe)) => {
                        this.sync_remote.browser_cdp_notice = format!(
                            "Connected: {} ({} open tab(s))",
                            probe.browser_version,
                            probe.tabs.len()
                        );
                        this.sync_remote.browser_cdp_probe = Some(probe);
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.browser_cdp_probe = None;
                        this.sync_remote.browser_cdp_notice = format!("CDP probe failed: {err}");
                    }
                    Err(err) => {
                        this.sync_remote.browser_cdp_notice = format!("CDP probe error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn launch_chrome_cdp_browser(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.sync_remote.browser_bridge_busy {
            return;
        }
        self.sync_remote.browser_bridge_busy = true;
        self.sync_remote.browser_cdp_notice = self
            .tr(
                "正在启动专用持久化浏览器并自动挂载内置桥接插件…",
                "Launching dedicated persistent browser with auto-mounted bridge extension…",
            )
            .into();
        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::launch_chrome_with_bridge(9222).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sync_remote.browser_bridge_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        let endpoint = "http://127.0.0.1:9222".to_string();
                        this.preferences.browser_cdp_url = endpoint.clone();
                        if let Some(sr) = this.sync_remote.inputs.as_ref() {
                            sr.browser_cdp_url_input
                                .update(cx, |i, cx| i.set_value(endpoint, window, cx));
                        }
                        this.schedule_save(cx);
                        this.sync_remote.browser_cdp_notice = msg;
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.browser_cdp_notice = format!("Launch failed: {err}");
                    }
                    Err(err) => {
                        this.sync_remote.browser_cdp_notice = format!("Launch task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_chrome_native_remote_debug(&mut self, cx: &mut Context<Self>) {
        match cnx_runtime::open_native_remote_debug_page() {
            Ok(msg) => {
                self.sync_remote.browser_cdp_notice = msg;
            }
            Err(err) => {
                self.sync_remote.browser_cdp_notice =
                    format!("Failed to open chrome://inspect/#remote-debugging: {err}");
            }
        }
        cx.notify();
    }

    pub fn run_browser_bridge_wizard(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.sync_remote.browser_bridge_busy {
            return;
        }
        self.sync_remote.browser_bridge_busy = true;
        self.sync_remote.browser_cdp_notice = self
            .tr(
                "正在释放内置桥接插件、复制路径并打开 chrome://extensions/…",
                "Releasing built-in bridge extension, copying path, and opening chrome://extensions/…",
            )
            .into();
        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::run_bridge_install_wizard().await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sync_remote.browser_bridge_busy = false;
                match res {
                    Ok(Ok(info)) => {
                        let endpoint = cnx_runtime::BRIDGE_ENDPOINT.to_string();
                        this.preferences.browser_cdp_url = endpoint.clone();
                        if let Some(sr) = this.sync_remote.inputs.as_ref() {
                            sr.browser_cdp_url_input
                                .update(cx, |i, cx| i.set_value(endpoint, window, cx));
                        }
                        this.schedule_save(cx);
                        this.sync_remote.browser_cdp_notice = format!(
                            "{} [copied={}, extensions_page={}, folder_revealed={}]",
                            info.notice,
                            info.copied_to_clipboard,
                            info.extensions_page_opened,
                            info.folder_revealed
                        );
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.browser_cdp_notice =
                            format!("Bridge wizard failed: {err}");
                    }
                    Err(err) => {
                        this.sync_remote.browser_cdp_notice =
                            format!("Bridge wizard task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn auto_guide_browser_bridge_install(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sync_remote.browser_bridge_busy {
            return;
        }
        self.sync_remote.browser_bridge_busy = true;
        self.sync_remote.browser_cdp_notice = self
            .tr(
                "正在通过辅助功能自动代点「开发者模式 / 加载已解压的扩展程序」…",
                "Using Accessibility to auto-click Developer mode / Load unpacked…",
            )
            .into();
        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::auto_guide_bridge_extension_install().await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sync_remote.browser_bridge_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        let endpoint = cnx_runtime::BRIDGE_ENDPOINT.to_string();
                        this.preferences.browser_cdp_url = endpoint.clone();
                        if let Some(sr) = this.sync_remote.inputs.as_ref() {
                            sr.browser_cdp_url_input
                                .update(cx, |i, cx| i.set_value(endpoint, window, cx));
                        }
                        this.schedule_save(cx);
                        this.sync_remote.browser_cdp_notice = msg;
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.browser_cdp_notice =
                            format!("Auto-guided install failed: {err}");
                    }
                    Err(err) => {
                        this.sync_remote.browser_cdp_notice =
                            format!("Auto-guided install task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn use_browser_bridge_endpoint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let endpoint = cnx_runtime::BRIDGE_ENDPOINT.to_string();
        self.preferences.browser_cdp_url = endpoint.clone();
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            sr.browser_cdp_url_input
                .update(cx, |i, cx| i.set_value(endpoint.clone(), window, cx));
        }
        self.schedule_save(cx);
        self.sync_remote.browser_cdp_notice = format!(
            "已切换到 Codex Native Browser Bridge ({endpoint})：请在目标标签页点击插件图标直到徽标显示 ON"
        );
        self.test_chrome_cdp_bridge(cx);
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
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_pr_diff(&ws, pr.number, &proxy).map(|d| (pr, d)));
        cx.spawn_in(window, async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok((pr, diff))) => {
                        this.new_conversation(window, cx);
                        this.session.title = format!("Review PR #{}", pr.number);
                        let prompt = github::format_pr_ai_review_prompt(&pr, &diff);
                        this.submit_prompt(prompt, cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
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
        self.ensure_github_inputs(window, cx);
        let body = self
            .gh
            .inputs
            .as_ref()
            .map(|g| g.gh_review_body_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let event = self.gh.gh_review_event;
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
            self.gh.gh_error = self
                .tr(
                    "请填写 Review 总结或先添加行内评论",
                    "Enter a review summary or add inline comments first",
                )
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            github::submit_pr_review(&ws, pr_number, event, &body, &comments, &proxy)
        });
        if let Some(g) = self.gh.inputs.as_ref() {
            g.gh_review_body_input
                .update(cx, |i, cx| i.clean(window, cx));
        }
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review.comments.clear();
                        this.review_ui.review_action_notice =
                            format!("Submitted {} review to PR #{pr_number}", event.label());
                        this.load_pr_comments_panel(pr_number, cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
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
        if !cnx_runtime::worktree::is_git_repo(&ws) {
            self.start_thread_from_issue(issue, window, cx);
            return;
        }
        let new_id = format!("issue-{}-{}", issue.number, &desktop_state::new_id()[..6]);
        let thread_id = new_id.clone();
        let worker = self
            .runtime
            .spawn_blocking(move || cnx_runtime::worktree::create_thread_worktree(&ws, &new_id));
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
                        this.aux_ui
                            .session_linked_issues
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
        let next_idx = match self.skill_prompt.prompt_history_cursor {
            None => {
                self.skill_prompt.prompt_history_stashed_draft =
                    self.input_state.read(cx).value().to_string();
                len - 1
            }
            Some(0) => 0,
            Some(cur) => cur - 1,
        };
        let entry = self.preferences.prompt_history[next_idx].clone();
        self.skill_prompt.prompt_history_cursor = Some(next_idx);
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
        let Some(cur) = self.skill_prompt.prompt_history_cursor else {
            return false;
        };
        let len = self.preferences.prompt_history.len();
        if cur + 1 < len {
            let next_idx = cur + 1;
            let entry = self.preferences.prompt_history[next_idx].clone();
            self.skill_prompt.prompt_history_cursor = Some(next_idx);
            self.input_state
                .update(cx, |i, cx| i.set_value(entry, window, cx));
        } else {
            self.skill_prompt.prompt_history_cursor = None;
            let draft = std::mem::take(&mut self.skill_prompt.prompt_history_stashed_draft);
            self.input_state
                .update(cx, |i, cx| i.set_value(draft, window, cx));
        }
        cx.notify();
        true
    }
}
