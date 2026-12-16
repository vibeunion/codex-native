use super::*;
use std::path::Path;

pub(crate) use ui_state::HookTrustAuditEntry;

pub(crate) fn evaluate_hook_trust_entries_blocking(
    ws: &Path,
    policy: &cnx_runtime::HookExecutionPolicy,
    lifecycle_hooks: &[cnx_runtime::HookConfig],
    plugin_hooks: &[cnx_runtime::HookConfig],
) -> Vec<HookTrustAuditEntry> {
    let mut all_hooks = cnx_runtime::load_system_managed_hooks();
    for h in lifecycle_hooks {
        if !all_hooks.iter().any(|x| x.id == h.id) {
            all_hooks.push(h.clone());
        }
    }
    let home = cnx_runtime::workspace_context::user_home_dir();
    for h in cnx_runtime::hooks::load_global_codex_hooks(home.as_deref()) {
        if !all_hooks.iter().any(|x| x.id == h.id) {
            all_hooks.push(h);
        }
    }
    for h in plugin_hooks {
        if !all_hooks.iter().any(|x| x.id == h.id) {
            all_hooks.push(h.clone());
        }
    }
    for h in cnx_runtime::hooks::load_workspace_hooks(ws) {
        if !all_hooks.iter().any(|x| x.id == h.id) {
            all_hooks.push(h);
        }
    }
    all_hooks
        .into_iter()
        .map(|hook| {
            let trust_key = cnx_runtime::hook_trust_key(&hook, Some(ws));
            let status = cnx_runtime::evaluate_hook_trust(&hook, Some(ws), policy);
            HookTrustAuditEntry {
                hook,
                trust_key,
                status,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CheckoutConfirmGuardOutcome {
    ArmedFirstClick,
    ConfirmedSameCheckout,
    AbortedCheckoutChanged,
}

pub(crate) fn cdp_modifiers_bitmask(m: &gpui::Modifiers) -> u8 {
    let mut mask = 0u8;
    if m.alt {
        mask |= 1;
    }
    if m.control {
        mask |= 2;
    }
    if m.platform {
        mask |= 4;
    }
    if m.shift {
        mask |= 8;
    }
    mask
}

pub(crate) fn map_gpui_key_to_cdp_key(ks: &gpui::Keystroke) -> Option<String> {
    match ks.key.as_str() {
        "enter" => Some("Enter".into()),
        "backspace" => Some("Backspace".into()),
        "tab" => Some("Tab".into()),
        "escape" => Some("Escape".into()),
        "up" => Some("ArrowUp".into()),
        "down" => Some("ArrowDown".into()),
        "left" => Some("ArrowLeft".into()),
        "right" => Some("ArrowRight".into()),
        "space" => Some(" ".into()),
        "delete" => Some("Delete".into()),
        "home" => Some("Home".into()),
        "end" => Some("End".into()),
        "pageup" => Some("PageUp".into()),
        "pagedown" => Some("PageDown".into()),
        "shift" => Some("Shift".into()),
        "control" => Some("Control".into()),
        "alt" => Some("Alt".into()),
        "platform" | "cmd" | "super" => Some("Meta".into()),
        _ => {
            if let Some(ch) = ks.key_char.as_ref().filter(|s| !s.is_empty()) {
                Some(ch.clone())
            } else if ks.key.chars().count() == 1 {
                Some(ks.key.clone())
            } else {
                None
            }
        }
    }
}

/// If `raw_text` is a single pasted local image file path or `file://` URL, reads its bytes
/// immediately into memory so moving or deleting the source image before sending never breaks
/// the draft attachment (`#62687`).
pub(crate) fn try_read_pasted_local_image_bytes(
    raw_text: &str,
    workspace_dir: &Path,
) -> Option<(Vec<u8>, String)> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.len() > 1024 {
        return None;
    }
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
        .unwrap_or(trimmed)
        .trim();
    let path_str = if let Some(file_url_rest) = unquoted.strip_prefix("file://") {
        file_url_rest
    } else {
        unquoted
    };
    let expanded = if let Some(home_rel) = path_str.strip_prefix("~/") {
        cnx_runtime::workspace_context::user_home_dir()?.join(home_rel)
    } else {
        let p = Path::new(path_str);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            workspace_dir.join(p)
        }
    };
    let ext = expanded
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
        return None;
    }
    let meta = std::fs::metadata(&expanded).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > 20 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&expanded).ok()?;
    let norm_ext = if ext == "jpeg" { "jpg".into() } else { ext };
    Some((bytes, norm_ext))
}

fn current_checkout_fingerprint(workspace_dir: &Path) -> (String, String) {
    let root = workspace_dir.to_string_lossy().to_string();
    let head_path = workspace_dir.join(".git").join("HEAD");
    let head_sig = std::fs::read_to_string(&head_path)
        .ok()
        .map(|s| s.trim().to_string())
        .or_else(|| cnx_runtime::worktree::current_branch(workspace_dir).ok())
        .unwrap_or_else(|| "detached".into());
    (root, head_sig)
}

impl PiDesktopApp {
    pub(crate) fn current_hook_execution_policy(
        &self,
        session_id: &str,
    ) -> cnx_runtime::HookExecutionPolicy {
        cnx_runtime::HookExecutionPolicy {
            enforce_non_managed_trust: self.preferences.enforce_hook_hash_trust,
            allow_managed_hooks_only: false,
            trusted_hook_hashes: self.preferences.trusted_hook_hashes.clone(),
            session_id: session_id.to_string(),
        }
    }

    pub(crate) fn collect_hook_trust_entries(&self) -> Vec<HookTrustAuditEntry> {
        let ws = self.active_workspace_dir();
        let policy = self.current_hook_execution_policy(&self.session.id);
        let plugin_hooks: Vec<cnx_runtime::HookConfig> = self
            .codex_eco
            .codex_plugins
            .as_ref()
            .map(|snap| snap.active_hooks(&self.preferences.codex_plugin_overrides))
            .unwrap_or_default();
        evaluate_hook_trust_entries_blocking(
            &ws,
            &policy,
            &self.policy_hooks.lifecycle_hooks,
            &plugin_hooks,
        )
    }

    pub(crate) fn trust_single_hook_hash_action(
        &mut self,
        trust_key: String,
        sha256: String,
        cx: &mut Context<Self>,
    ) {
        self.preferences
            .trusted_hook_hashes
            .insert(trust_key, sha256);
        self.invalidate_hook_trust_cache();
        self.schedule_save(cx);
        self.status_message = self
            .tr(
                "已信任该 Hook 当前 SHA-256 指纹（后续若磁盘被修改将自动重新拦截）",
                "Trusted hook SHA-256 hash (future disk edits will require re-approval)",
            )
            .into();
        cx.notify();
    }

    pub(crate) fn revoke_hook_hash_trust_action(
        &mut self,
        trust_key: String,
        cx: &mut Context<Self>,
    ) {
        self.preferences.trusted_hook_hashes.remove(&trust_key);
        self.invalidate_hook_trust_cache();
        self.schedule_save(cx);
        self.status_message = self
            .tr("已撤销该 Hook 信任授权", "Revoked hook trust approval")
            .into();
        cx.notify();
    }

    pub(crate) fn trust_all_pending_hooks_action(&mut self, cx: &mut Context<Self>) {
        let entries = self.collect_hook_trust_entries();
        let mut count = 0usize;
        for entry in entries {
            if let cnx_runtime::HookTrustStatus::NeedsReview { current_hash, .. } = entry.status {
                self.preferences
                    .trusted_hook_hashes
                    .insert(entry.trust_key, current_hash);
                count += 1;
            }
        }
        self.invalidate_hook_trust_cache();
        self.schedule_save(cx);
        self.status_message = if self.language == Language::Chinese {
            format!("已批量信任 {count} 条待审 Hook 的当前 SHA-256 指纹")
        } else {
            format!("Trusted current SHA-256 hashes for {count} pending hook(s)")
        };
        cx.notify();
    }

    pub(crate) fn stop_background_exec_process_action(
        &mut self,
        proc_session_id: String,
        cx: &mut Context<Self>,
    ) {
        let pm = self.dev_preview.agent_process_manager.clone();
        let id_clone = proc_session_id.clone();
        cx.spawn(async move |this, cx| {
            let _ = pm.stop_process(&id_clone).await;
            let _ = this.update(cx, |this, cx| {
                this.status_message = if this.language == Language::Chinese {
                    format!("已终止后台命令 {proc_session_id}")
                } else {
                    format!("Stopped background command {proc_session_id}")
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn apply_prompt_preset_slot_action(
        &mut self,
        slot: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(preset) = self
            .preferences
            .prompt_presets
            .iter()
            .find(|p| p.slot == slot)
            .cloned()
        else {
            return;
        };
        self.aux_ui.presets_popover_open = false;
        self.input_state.update(cx, |inp, cx| {
            inp.set_value(preset.prompt.clone(), window, cx);
            inp.focus(window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), preset.prompt);
        self.status_message = if self.language == Language::Chinese {
            format!("已载入快捷槽 #{}：{}", slot, preset.label)
        } else {
            format!("Loaded preset #{}: {}", slot, preset.label)
        };
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn save_current_draft_as_preset_slot_action(
        &mut self,
        slot: u8,
        cx: &mut Context<Self>,
    ) {
        let current = self.input_state.read(cx).value().trim().to_string();
        if current.is_empty() {
            self.status_message = self
                .tr(
                    "请先在输入框输入要保存到该槽位的提示词或斜杠命令",
                    "Type a prompt or slash command in the composer first to save into this preset slot",
                )
                .into();
            cx.notify();
            return;
        }
        let short_label: String = current
            .lines()
            .next()
            .unwrap_or(&current)
            .chars()
            .take(42)
            .collect();
        if let Some(existing) = self
            .preferences
            .prompt_presets
            .iter_mut()
            .find(|p| p.slot == slot)
        {
            existing.label = short_label;
            existing.prompt = current;
        } else {
            self.preferences
                .prompt_presets
                .push(desktop_state::PromptPresetSlot {
                    slot,
                    label: short_label,
                    prompt: current,
                });
        }
        self.schedule_save(cx);
        self.status_message = if self.language == Language::Chinese {
            format!("已将当前输入保存至 /presets 槽位 #{slot}")
        } else {
            format!("Saved current draft into /presets slot #{slot}")
        };
        cx.notify();
    }

    /// Checkout-switch guard (`Codex app 26.1204`): if the user switches branch or worktree
    /// while confirming Revert or Delete, cancels the stale confirmation and asks to retry
    /// in the new checkout.
    pub(crate) fn verify_or_arm_checkout_guarded_confirm(
        &mut self,
        action_key: &str,
    ) -> CheckoutConfirmGuardOutcome {
        let ws = self.active_workspace_dir();
        let (cur_root, cur_head) = current_checkout_fingerprint(&ws);
        match self.aux_ui.pending_destructive_confirm.take() {
            Some((saved_key, saved_root, saved_head)) if saved_key == action_key => {
                if saved_root == cur_root && saved_head == cur_head {
                    CheckoutConfirmGuardOutcome::ConfirmedSameCheckout
                } else {
                    CheckoutConfirmGuardOutcome::AbortedCheckoutChanged
                }
            }
            _ => {
                self.aux_ui.pending_destructive_confirm =
                    Some((action_key.to_string(), cur_root, cur_head));
                CheckoutConfirmGuardOutcome::ArmedFirstClick
            }
        }
    }

    pub(crate) fn toggle_voice_mute_f9_action(&mut self, cx: &mut Context<Self>) {
        self.preferences.voice_muted = !self.preferences.voice_muted;
        if self.preferences.voice_muted {
            crate::notifications::stop_speaking_aloud();
        }
        self.schedule_save(cx);
        self.status_message = if self.preferences.voice_muted {
            self.tr("语音与朗读已静音 (F9)", "Voice & Read Aloud muted (F9)")
                .into()
        } else {
            self.tr("已解除语音静音 (F9)", "Voice unmuted (F9)").into()
        };
        cx.notify();
    }

    pub(crate) fn read_aloud_message_action(&mut self, text: String, cx: &mut Context<Self>) {
        if self.preferences.voice_muted {
            self.status_message = self
                .tr(
                    "当前处于语音静音状态，按 F9 解除静音后即可朗读",
                    "Voice is muted; press F9 to unmute before using Read Aloud",
                )
                .into();
            cx.notify();
            return;
        }
        crate::notifications::stop_speaking_aloud();
        crate::notifications::speak_text_aloud(&text);
        self.status_message = self
            .tr(
                "正在朗读回复内容（按 F9 可随时静音停止）",
                "Reading reply aloud (press F9 to mute/stop)",
            )
            .into();
        cx.notify();
    }

    pub(crate) fn handle_browser_canvas_key_up(
        &mut self,
        event: &gpui::KeyUpEvent,
        cx: &mut Context<Self>,
    ) {
        if self.overlay_ui.preview_mode != PreviewInteractionMode::Interact {
            return;
        }
        let ks = &event.keystroke;
        let Some(cdp_key) = map_gpui_key_to_cdp_key(ks) else {
            return;
        };
        let modifiers = cdp_modifiers_bitmask(&ks.modifiers);
        self.preview_cdp_interact_action(
            cnx_runtime::CdpInteractionKind::KeyEvent {
                event_type: "keyUp".into(),
                key: cdp_key,
                modifiers,
            },
            cx,
        );
    }

    fn current_active_endpoint_and_model(&self) -> (Option<String>, String) {
        let model_id = self
            .session
            .model
            .clone()
            .unwrap_or_else(|| self.effective_model_id());
        if let Some(sticky_prov) = self
            .session
            .model_provider
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            if let Some(ch) = self
                .provider_ui
                .provider_registry
                .channels
                .iter()
                .find(|c| c.id == sticky_prov || c.name.eq_ignore_ascii_case(sticky_prov))
            {
                return (Some(ch.base_url.clone()), model_id);
            }
            if let Some((base_url, resolved_model)) = self
                .provider_ui
                .provider_registry
                .resolve_endpoint_and_model(sticky_prov)
            {
                return (Some(base_url), resolved_model);
            }
        }
        if let Some((base_url, resolved_model)) = self
            .provider_ui
            .provider_registry
            .resolve_endpoint_and_model(&model_id)
            .or_else(|| {
                self.provider_ui
                    .provider_registry
                    .active_model()
                    .and_then(|active| {
                        self.provider_ui
                            .provider_registry
                            .resolve_endpoint_and_model(&active.key)
                    })
            })
        {
            return (Some(base_url), resolved_model);
        }
        (
            (!self.api_base.trim().is_empty()).then(|| self.api_base.clone()),
            model_id,
        )
    }

    pub(crate) fn active_endpoint_supports_persistent_cache(&self) -> bool {
        let (base, model_id) = self.current_active_endpoint_and_model();
        cnx_runtime::endpoint_supports_persistent_prompt_cache(base.as_deref(), &model_id)
    }

    pub(crate) fn active_endpoint_supports_fast_tier(&self) -> bool {
        let (base, model_id) = self.current_active_endpoint_and_model();
        cnx_runtime::endpoint_supports_openai_service_tier(base.as_deref(), &model_id)
    }

    pub(crate) fn set_reasoning_summary_mode(
        &mut self,
        mode: cnx_runtime::ReasoningSummaryMode,
        cx: &mut Context<Self>,
    ) {
        self.preferences.reasoning_summary = mode;
        self.schedule_save(cx);
        let lbl = if self.language == Language::Chinese {
            mode.label_zh()
        } else {
            mode.label_en()
        };
        self.status_message = if self.language == Language::Chinese {
            format!("思考摘要模式已切换为：{lbl}")
        } else {
            format!("Reasoning summary mode set to: {lbl}")
        };
        cx.notify();
    }

    pub(crate) fn stop_all_active_subagents_action(&mut self, cx: &mut Context<Self>) {
        let mut stopped_signals = 0usize;
        for run in self.active_runs.values() {
            stopped_signals += run.workflow_controls.stop_all();
        }
        self.status_message = if self.language == Language::Chinese {
            format!("已向活跃子智能体发送停止指令（触发 {stopped_signals} 个取消信号）")
        } else {
            format!("Requested stop for all active subagents ({stopped_signals} cancel signal(s))")
        };
        cx.notify();
    }

    pub(crate) fn maybe_export_otlp_turn_span_on_completion(
        &self,
        session_id: &str,
        start_unix_secs: u64,
        error_opt: Option<String>,
    ) {
        if !self.preferences.otlp_gateway_export_enabled {
            return;
        }
        let (active_base, model_id) = self.current_active_endpoint_and_model();
        let endpoint = if !self.preferences.otlp_endpoint_override.trim().is_empty() {
            self.preferences.otlp_endpoint_override.trim().to_string()
        } else if let Some(b) = active_base.filter(|s| !s.trim().is_empty()) {
            b
        } else {
            return;
        };
        let bearer = (!self.api_key.trim().is_empty()).then(|| self.api_key.clone());
        let telem = self.aux_ui.last_provider_telemetry.as_ref();
        let input_tokens = telem.and_then(|t| t.input_tokens).unwrap_or(0);
        let output_tokens = telem.and_then(|t| t.output_tokens).unwrap_or(0);
        let tool_calls = self
            .session_ref(session_id)
            .map(|s| {
                s.messages
                    .iter()
                    .filter_map(|m| m.tool_calls.as_ref().map(|c| c.len() as u64))
                    .sum()
            })
            .unwrap_or(0);
        let now_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let start_ns = if start_unix_secs > 0 {
            start_unix_secs.saturating_mul(1_000_000_000).min(now_ns)
        } else {
            now_ns
        };
        let provider = self
            .session_ref(session_id)
            .and_then(|s| s.model_provider.clone())
            .unwrap_or_else(|| "openai".into());
        let span = cnx_runtime::quota_otel::OtlpTurnSpan {
            session_id: session_id.to_string(),
            model: model_id,
            provider,
            start_unix_nano: start_ns,
            end_unix_nano: now_ns,
            input_tokens,
            output_tokens,
            tool_calls,
            ok: error_opt.is_none(),
            error_message: error_opt,
        };
        std::mem::drop(self.runtime.spawn(async move {
            let _ = cnx_runtime::quota_otel::export_otlp_turn_telemetry(
                &endpoint,
                bearer.as_deref(),
                &span,
            )
            .await;
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::try_read_pasted_local_image_bytes;

    #[std::prelude::v1::test]
    fn pasted_local_image_path_creates_private_byte_copy_surviving_source_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let img_path = dir.path().join("shot.png");
        let fake_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        std::fs::write(&img_path, &fake_png).unwrap();

        let (copied_bytes, ext) =
            try_read_pasted_local_image_bytes(&img_path.to_string_lossy(), dir.path()).unwrap();
        // Delete original file immediately after paste
        std::fs::remove_file(&img_path).unwrap();
        assert!(!img_path.exists());
        assert_eq!(ext, "png");
        assert_eq!(copied_bytes, fake_png);
    }
}
