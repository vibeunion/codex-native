use super::*;

impl PiDesktopApp {
    pub(super) fn start_local_command_for_session(
        &mut self,
        session_id: String,
        generation: u64,
        command: String,
        cx: &mut Context<Self>,
    ) {
        let run_workspace = self.session_workspace_dir(&session_id);
        let plan_mode = self.plan_mode_sessions.contains(&session_id);
        let sess_profile_override = self
            .session_ref(&session_id)
            .and_then(|s| parse_session_policy_profile_override(s.policy_profile_override.as_deref()));
        let sess_sandbox_override = self
            .session_ref(&session_id)
            .and_then(|s| parse_session_sandbox_mode_override(s.sandbox_mode_override.as_deref()));
        let effective_profile = resolve_effective_policy_profile(
            sess_profile_override,
            self.project_overrides.policy_profile,
            self.preferences.policy_profile,
            self.preferences.engine,
            self.session_ref(&session_id).map(|s| s.engine),
        );
        let effective_sandbox = resolve_effective_sandbox_mode(
            plan_mode,
            sess_sandbox_override,
            self.project_overrides.sandbox_mode,
            self.preferences.sandbox_mode,
            effective_profile,
        );
        let workspace_trusted = self.is_workspace_trusted(&run_workspace);
        let mut spec =
            cnx_runtime::AgentAssemblySpec::new(run_workspace, self.agent.model_config.clone());
        spec.policy_options.profile = effective_profile;
        spec.policy_options.plan_mode = plan_mode;
        spec.policy_options.workspace_trusted = workspace_trusted;
        spec.policy_options.sandbox_config.mode = effective_sandbox;
        let agent = cnx_runtime::AgentAssembler::assemble(spec);
        let id = desktop_state::new_id();
        let mut call = Message::assistant("");
        call.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: id.clone(),
            name: "bash".into(),
            arguments: serde_json::json!({"command":command}),
        }]);
        if let Some(target) = self.session_mut(&session_id) {
            target.messages.push(call);
        }
        self.persist_active_session();
        if !self.persistence.storage_error.is_empty() {
            let err_msg = self
                .tr(
                    "历史记录无法保存，命令未启动。",
                    "History could not be saved. The command was not started.",
                )
                .to_string();
            if let Some(target) = self.session_mut(&session_id) {
                target
                    .messages
                    .push(Message::tool_result(id, "bash", err_msg, true));
            }
            self.fail_unsaved_run_for_session(&session_id, cx);
            return;
        }
        let worker = self.runtime.spawn(async move {
            let start = std::time::Instant::now();
            let result = match agent.tools.get("bash") {
                Some(tool) => tool.execute(serde_json::json!({"command":command})).await,
                None => Err(anyhow::anyhow!("bash is unavailable")),
            };
            (result, start.elapsed())
        });
        if let Some(run) = self.active_runs.get_mut(&session_id) {
            if run.generation == generation {
                run.abort_handle = Some(worker.abort_handle());
            }
        }
        cx.spawn(async move |this, cx| {
            let outcome = worker.await;
            let _ = this.update(cx, |this, cx| {
                let Some(run_stopped) = this
                    .active_runs
                    .get(&session_id)
                    .filter(|r| r.generation == generation)
                    .map(|r| r.stopped)
                else {
                    return;
                };
                let (output, is_error) = match outcome {
                    Ok((Ok(output), elapsed)) => {
                        (format!("{output}\n\n{:.2}s", elapsed.as_secs_f32()), false)
                    }
                    Ok((Err(error), _)) => (error.to_string(), true),
                    Err(error) => (error.to_string(), true),
                };
                if is_error && !run_stopped {
                    this.task_states
                        .entry(session_id.clone())
                        .or_default()
                        .error = Some(output.clone());
                    if this.session.id == session_id {
                        this.run_error = Some(output.clone());
                    }
                }
                if let Some(target) = this.session_mut(&session_id) {
                    target.messages.push(Message::tool_result(
                        id.clone(),
                        "bash",
                        output,
                        is_error,
                    ));
                }
                if is_error {
                    this.transcript_ui.expanded_tools.insert(id);
                }
                this.finish_run_for_session(&session_id, cx);
            });
        })
        .detach();
    }
}
