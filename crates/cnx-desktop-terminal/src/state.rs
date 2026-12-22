//! Typed `TerminalUiState` domain state slot and narrow `TerminalHost`-decoupled
//! workspace synchronization, DLP non-zero exit triage, AI error diagnosis, and compiler jump dispatchers.

use crate::pty_terminal::{extract_file_line_ref, PtyManager};
use crate::terminal_split::{TerminalPaneRuntime, TerminalWorkspaceTab};
use cnx_app::{file_browser, i18n::I18nText, review};
use cnx_desktop_kernel::{
    StateSlot, TerminalHost, DOMAIN_COMPOSER, DOMAIN_REVIEW, DOMAIN_TERMINAL,
};
use gpui_kit::component::input::InputState;
use gpui_kit::gpui::{
    AppContext, Context, Entity, FocusHandle, ScrollHandle, SharedString, Task,
    UniformListScrollHandle, Window,
};
use std::cell::Cell;
use std::collections::HashSet;

fn new_terminal_input<V: 'static>(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

pub struct TerminalUiState {
    pub terminal_visible: bool,
    pub terminal_detached: bool,
    pub terminal_tools_drawer_open: bool,
    pub terminal_workspaces: Vec<TerminalWorkspaceTab>,
    pub active_workspace_group_id: Option<String>,
    pub next_terminal_seq: usize,
    pub terminal_input: Entity<InputState>,
    pub terminal_output_scroll: ScrollHandle,
    pub pty_poll_task: Option<Task<()>>,
    pub terminal_action_editor_open: bool,
    pub terminal_action_label_input: Entity<InputState>,
    pub terminal_action_cmd_input: Entity<InputState>,
    pub terminal_search_input: Entity<InputState>,
    pub terminal_pty_focus: FocusHandle,
    pub pty_rename_input: Entity<InputState>,
    pub terminal_broadcast_open: bool,
    pub terminal_broadcast_input: Entity<InputState>,
    pub pty_snippets_open: bool,
    pub pty_snippet_store: file_browser::TerminalSnippetStore,
    pub pty_snippet_input: Option<Entity<InputState>>,
    pub pty_snippet_filter_input: Option<Entity<InputState>>,
    pub terminal_pty_scroll: UniformListScrollHandle,
    pub terminal_last_ver: Cell<(u64, u64)>,
    pub terminal_notice: Option<String>,
    /// Locally executed commands typed into the Logs-mode command box, shown alongside the
    /// Agent bash tool results so the Logs drawer always reflects what the user ran.
    pub log_mode_entries: Vec<crate::log_mode::LogModeEntry>,
    pub next_log_mode_seq: usize,
}

impl StateSlot for TerminalUiState {
    const DOMAIN_MASK: u8 = DOMAIN_TERMINAL;
}

impl TerminalUiState {
    pub fn new<V: 'static>(t: &'static I18nText, window: &mut Window, cx: &mut Context<V>) -> Self {
        Self {
            terminal_visible: false,
            terminal_detached: false,
            terminal_tools_drawer_open: false,
            terminal_workspaces: Vec::new(),
            active_workspace_group_id: None,
            next_terminal_seq: 1,
            terminal_input: new_terminal_input(t.ph_terminal_cmd, window, cx),
            terminal_output_scroll: ScrollHandle::new(),
            pty_poll_task: None,
            terminal_action_editor_open: false,
            terminal_action_label_input: new_terminal_input(t.ph_terminal_action_label, window, cx),
            terminal_action_cmd_input: new_terminal_input(t.ph_terminal_action_cmd, window, cx),
            terminal_search_input: new_terminal_input("搜索终端输出...", window, cx),
            terminal_pty_focus: cx.focus_handle(),
            pty_rename_input: new_terminal_input("Tab name...", window, cx),
            terminal_broadcast_open: false,
            terminal_broadcast_input: new_terminal_input("向全部 PTY 标签广播命令...", window, cx),
            pty_snippets_open: false,
            pty_snippet_store: file_browser::TerminalSnippetStore::default(),
            pty_snippet_input: None,
            pty_snippet_filter_input: None,
            terminal_pty_scroll: UniformListScrollHandle::new(),
            terminal_last_ver: Cell::new((0, 0)),
            terminal_notice: None,
            log_mode_entries: Vec::new(),
            next_log_mode_seq: 0,
        }
    }

    /// Synchronizes `terminal_workspaces` with live `pty_manager.tabs` without borrowing the root shell:
    /// - Prunes closed PTY tabs from split trees (collapsing empty splits and removing empty workspaces)
    /// - Adopts any newly opened `PtyTab` into its own top-level `TerminalWorkspaceTab`
    /// - Repairs `active_workspace_group_id`, `focused_pane_id`, and `pty_manager.active_tab_id`
    pub fn sync_workspaces_with(
        &mut self,
        pty_manager: &mut PtyManager,
        mut make_focus: impl FnMut() -> Option<FocusHandle>,
    ) {
        sync_workspace_tabs(
            &mut self.terminal_workspaces,
            &mut self.active_workspace_group_id,
            &mut self.next_terminal_seq,
            pty_manager,
            &mut make_focus,
        );
    }
}

/// Core split-tree & PTY tab reconciler decoupled from GPUI window state so both live views
/// and headless unit tests can verify tab adoption, split pruning, and active focus repair.
pub fn sync_workspace_tabs(
    terminal_workspaces: &mut Vec<TerminalWorkspaceTab>,
    active_workspace_group_id: &mut Option<String>,
    next_terminal_seq: &mut usize,
    pty_manager: &mut PtyManager,
    make_focus: &mut dyn FnMut() -> Option<FocusHandle>,
) {
    let alive_ids: Vec<String> = pty_manager.tabs.iter().map(|t| t.id.clone()).collect();
    let alive_ref: HashSet<&str> = alive_ids.iter().map(String::as_str).collect();

    let prev_workspaces = std::mem::take(terminal_workspaces);
    let mut kept = Vec::with_capacity(prev_workspaces.len());
    for mut ws in prev_workspaces {
        if let Some(pruned_root) = ws.root.prune_missing_tabs(&alive_ref) {
            ws.root = pruned_root;
            ws.ensure_valid_focus();
            kept.push(ws);
        }
    }

    let mut covered: HashSet<String> = HashSet::new();
    for ws in &kept {
        let mut ids = Vec::new();
        ws.root.collect_pty_tab_ids(&mut ids);
        for id in ids {
            covered.insert(id);
        }
    }

    for tab_id in &alive_ids {
        if !covered.contains(tab_id) {
            let seq = *next_terminal_seq;
            *next_terminal_seq = seq.saturating_add(1);
            let group_id = format!("term-ws-{seq}");
            let pane_id = format!("term-pane-{seq}");
            let pane =
                TerminalPaneRuntime::with_optional_focus(pane_id, tab_id.clone(), make_focus());
            kept.push(TerminalWorkspaceTab::new_single(group_id, pane));
        }
    }

    *terminal_workspaces = kept;

    if terminal_workspaces.is_empty() {
        *active_workspace_group_id = None;
        return;
    }

    let valid_active = active_workspace_group_id
        .as_deref()
        .is_some_and(|gid| terminal_workspaces.iter().any(|w| w.group_id == gid));

    if !valid_active {
        let preferred = pty_manager
            .active_tab_id
            .as_deref()
            .and_then(|tid| {
                terminal_workspaces
                    .iter()
                    .find(|w| w.root.contains_pty_tab(tid))
                    .map(|w| w.group_id.clone())
            })
            .unwrap_or_else(|| terminal_workspaces[0].group_id.clone());
        *active_workspace_group_id = Some(preferred);
    }

    if let Some(active_gid) = active_workspace_group_id.as_deref() {
        if let Some(ws) = terminal_workspaces
            .iter()
            .find(|w| w.group_id == active_gid)
        {
            let focused_tab = ws.focused_pane().pty_tab_id.clone();
            if pty_manager.active_tab_id.as_deref() != Some(focused_tab.as_str()) {
                pty_manager.active_tab_id = Some(focused_tab);
            }
        }
    }
}

/// Dismisses the non-zero exit banner on `tab_id`, builds a DLP-redacted triage prompt in the
/// active UI language, and stages it into the composer draft via `&mut dyn TerminalHost`.
pub fn dispatch_nonzero_exit_triage(
    pty_manager: &PtyManager,
    tab_id: &str,
    max_lines: usize,
    host: &mut dyn TerminalHost,
) -> bool {
    let is_zh = host.shell().chinese;
    let Some(prompt) = pty_manager.tabs.iter().find(|t| t.id == tab_id).map(|t| {
        t.dismiss_failure_banner();
        t.build_redacted_terminal_triage_prompt(max_lines, is_zh)
    }) else {
        return false;
    };
    host.stage_terminal_triage_draft(prompt);
    host.bump_epochs(DOMAIN_TERMINAL | DOMAIN_COMPOSER);
    true
}

/// Collects recent terminal output (from the active PTY tab or fallback agent bash tool log),
/// attaches the first matched workspace compiler `file:line` snippet if available, and dispatches
/// an immediate AI diagnosis turn through `&mut dyn TerminalHost`.
pub fn dispatch_terminal_fix_request(
    pty_manager: &PtyManager,
    fallback_bash_log: Option<&str>,
    host: &mut dyn TerminalHost,
) -> bool {
    if host.shell().is_executing {
        return false;
    }
    let tail = if let Some(tab) = pty_manager.active_tab() {
        tab.tail_plain_text(120)
    } else {
        fallback_bash_log.unwrap_or_default().to_string()
    };
    if tail.trim().is_empty() {
        return false;
    }
    let ws = host.active_workspace();
    let file_excerpt = tail
        .lines()
        .filter_map(extract_file_line_ref)
        .find_map(|(rel, ln)| {
            let safe = review::workspace_relative_path(ws, &rel)?;
            let content = file_browser::read_preview_file(ws, &safe, 64 * 1024).ok()?;
            let lo = ln.saturating_sub(6).max(1);
            let hi = ln + 6;
            let snippet = file_browser::format_line_range_snippet(&safe, &content, lo, hi);
            Some(format!(
                "\n\nRelevant source around `{safe}:{ln}`:\n```text\n{snippet}\n```"
            ))
        })
        .unwrap_or_default();
    let prompt = format!(
        "Analyze and fix the errors in this terminal output:\n```text\n{}\n```{file_excerpt}",
        tail.chars().take(8000).collect::<String>()
    );
    host.submit_terminal_triage(prompt);
    true
}

/// Routes a compiler `file:line` reference click from terminal output to the workspace file inspector
/// exclusively through `&mut dyn TerminalHost`.
pub fn dispatch_compiler_file_jump(rel_path: String, line: usize, host: &mut dyn TerminalHost) {
    host.open_compiler_file_ref(rel_path, line);
    host.bump_epochs(DOMAIN_REVIEW);
}

#[cfg(test)]
mod tests {
    use super::{
        dispatch_compiler_file_jump, dispatch_nonzero_exit_triage, dispatch_terminal_fix_request,
        sync_workspace_tabs, TerminalUiState,
    };
    use crate::pty_terminal::{PtyManager, PtyTab};
    use crate::terminal_split::SplitAxis;
    use cnx_desktop_kernel::{
        DesktopHost, HostEffectSink, KernelEffect, ShellSnapshot, StateSlot, TerminalHost,
        DOMAIN_COMPOSER, DOMAIN_REVIEW, DOMAIN_TERMINAL,
    };

    struct MockTerminalHost {
        shell: ShellSnapshot,
        effects: Vec<KernelEffect>,
    }

    impl HostEffectSink for MockTerminalHost {
        fn emit(&mut self, effect: KernelEffect) {
            self.effects.push(effect);
        }
    }

    impl DesktopHost for MockTerminalHost {
        fn shell(&self) -> &ShellSnapshot {
            &self.shell
        }
    }

    impl TerminalHost for MockTerminalHost {}

    #[test]
    fn terminal_ui_state_slot_binds_to_terminal_domain_mask() {
        assert_eq!(TerminalUiState::DOMAIN_MASK, DOMAIN_TERMINAL);
    }

    #[test]
    fn sync_workspace_tabs_adopts_new_tabs_prunes_closed_splits_and_repairs_focus() {
        let dir = std::env::temp_dir();
        let mut mgr = PtyManager::default();
        mgr.tabs.push(PtyTab::new_virtual(
            "pty-1".into(),
            "Shell 1".into(),
            dir.clone(),
        ));
        mgr.tabs
            .push(PtyTab::new_virtual("pty-2".into(), "Shell 2".into(), dir));
        mgr.active_tab_id = Some("pty-2".into());

        let mut workspaces = Vec::new();
        let mut active_gid = None;
        let mut seq = 1usize;
        sync_workspace_tabs(
            &mut workspaces,
            &mut active_gid,
            &mut seq,
            &mut mgr,
            &mut || None,
        );
        assert_eq!(workspaces.len(), 2);
        assert_eq!(active_gid.as_deref(), Some("term-ws-2"));

        // Split workspace 1 to host an extra pane pointing to pty-2, then close pty-1
        let extra_pane = crate::terminal_split::TerminalPaneRuntime::new_headless(
            "pane-extra".into(),
            "pty-2".into(),
        );
        assert!(workspaces[0].root.split_pane(
            "term-pane-1",
            "split-1".into(),
            SplitAxis::Horizontal,
            extra_pane,
        ));
        mgr.close_tab("pty-1");
        sync_workspace_tabs(
            &mut workspaces,
            &mut active_gid,
            &mut seq,
            &mut mgr,
            &mut || None,
        );
        assert_eq!(workspaces[0].root.pane_count(), 1);
        assert_eq!(workspaces[0].focused_pane().pty_tab_id, "pty-2");
    }

    #[test]
    fn terminal_host_dispatchers_redact_secrets_attach_source_and_emit_effects() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(
            tmp.path().join("src/main.rs"),
            "fn main() {\n    let broken: u32 = \"oops\";\n}\n",
        )
        .unwrap();

        let tab = PtyTab::new_virtual("pty-err".into(), "Shell 1".into(), tmp.path().to_path_buf());
        tab.push_virtual_output(
            "error[E0308]: mismatched types\n --> src/main.rs:2:23\nsecret sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz123456\n",
        );
        tab.record_command_exit(101, Some("cargo check"));

        let mut mgr = PtyManager::default();
        mgr.active_tab_id = Some("pty-err".into());
        mgr.tabs.push(tab);

        let mut host = MockTerminalHost {
            shell: ShellSnapshot {
                workspace_dir: tmp.path().to_path_buf(),
                chinese: false,
                is_executing: false,
                ..ShellSnapshot::default()
            },
            effects: Vec::new(),
        };

        assert!(dispatch_nonzero_exit_triage(&mgr, "pty-err", 40, &mut host));
        assert!(mgr.tabs[0].active_failure_banner().is_none());
        assert!(matches!(
            &host.effects[0],
            KernelEffect::StageComposerDraft { text, focus_composer: true }
                if text.contains("cargo check") && !text.contains("sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz123456")
        ));
        assert_eq!(
            host.effects[1],
            KernelEffect::BumpEpochs(DOMAIN_TERMINAL | DOMAIN_COMPOSER)
        );

        host.effects.clear();
        assert!(dispatch_terminal_fix_request(&mgr, None, &mut host));
        assert!(matches!(
            &host.effects[0],
            KernelEffect::SubmitPrompt { prompt, focus_composer: true }
                if prompt.contains("Relevant source around `src/main.rs:2`")
                    && prompt.contains("let broken: u32")
        ));

        host.effects.clear();
        dispatch_compiler_file_jump("src/main.rs".into(), 2, &mut host);
        assert_eq!(
            host.effects,
            vec![
                KernelEffect::OpenWorkspaceFile {
                    rel_path: "src/main.rs".into(),
                    line: Some(2),
                },
                KernelEffect::BumpEpochs(DOMAIN_REVIEW),
            ]
        );
    }
}
