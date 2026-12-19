//! Reactive read-only `ShellKernel` snapshot, buffered `KernelEffect` outbox,
//! and narrow domain `*Host` capability traits for extracted desktop sub-crates.

use crate::epochs::DomainRenderEpochs;
use crate::theme::{SemanticColors, ThemeColors, ThemePreference, TypeScale};
use crate::toast_stack::ToastKind;
use crate::widget_state_model::ComposerQuoteChip;
use gpui_kit::gpui::{px, App, Context, Pixels};
use std::path::{Path, PathBuf};

/// Read-only reactive snapshot of top-level shell state shared across all desktop sub-crates
/// via `Entity<ShellKernel>` without exposing `PiDesktopApp`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellSnapshot {
    pub workspace_dir: PathBuf,
    pub package_scope: Option<String>,
    pub active_session_id: String,
    pub chinese: bool,
    pub theme_preference: ThemePreference,
    pub dark_mode: bool,
    pub interface_font_px: u8,
    pub code_font_px: u8,
    pub terminal_font_px: u8,
    pub reduced_motion: bool,
    pub is_executing: bool,
    pub epochs: DomainRenderEpochs,
}

impl Default for ShellSnapshot {
    fn default() -> Self {
        Self {
            workspace_dir: PathBuf::new(),
            package_scope: None,
            active_session_id: String::new(),
            chinese: true,
            theme_preference: ThemePreference::Light,
            dark_mode: false,
            interface_font_px: 14,
            code_font_px: 13,
            terminal_font_px: 13,
            reduced_motion: false,
            is_executing: false,
            epochs: DomainRenderEpochs::default(),
        }
    }
}

impl ShellSnapshot {
    pub fn tr<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.chinese {
            zh
        } else {
            en
        }
    }

    pub fn type_scale(&self) -> TypeScale {
        TypeScale::from_base_px(f32::from(self.interface_font_px))
    }

    pub fn ui_text_px(&self, base: f32) -> Pixels {
        let clamped_pref = f32::from(self.interface_font_px.clamp(12, 20));
        px((base + (clamped_pref - 14.0)).max(10.0))
    }

    pub fn code_text_px(&self) -> Pixels {
        px(f32::from(self.code_font_px.clamp(11, 20)))
    }

    pub fn terminal_text_px(&self) -> Pixels {
        px(f32::from(self.terminal_font_px.clamp(11, 20)))
    }

    pub fn theme_colors(&self) -> ThemeColors {
        if self.dark_mode {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        }
    }

    pub fn semantic_colors(&self) -> SemanticColors {
        self.theme_colors().semantic(self.dark_mode)
    }
}

/// GPUI entity wrapper holding the latest `ShellSnapshot`.
/// Sub-crate views can `read(cx)` in `O(1)` without leasing the root application entity.
pub struct ShellKernel {
    snapshot: ShellSnapshot,
}

impl ShellKernel {
    pub fn new(snapshot: ShellSnapshot) -> Self {
        Self { snapshot }
    }

    pub fn snapshot(&self) -> &ShellSnapshot {
        &self.snapshot
    }

    /// Updates the stored snapshot and notifies observers only when a field actually changed.
    pub fn sync(&mut self, next: ShellSnapshot, cx: &mut Context<Self>) -> bool {
        if self.snapshot == next {
            return false;
        }
        self.snapshot = next;
        cx.notify();
        true
    }
}

/// Cross-domain side effects buffered by extracted sub-crates and flushed atomically by `cnx-desktop`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KernelEffect {
    BumpEpochs(u8),
    PushToast {
        kind: ToastKind,
        title: String,
        detail: Option<String>,
    },
    AttachQuoteChip(Box<ComposerQuoteChip>),
    AttachFileLocation {
        rel_path: String,
        line: Option<usize>,
    },
    StageComposerDraft {
        text: String,
        focus_composer: bool,
    },
    SubmitPrompt {
        prompt: String,
        focus_composer: bool,
    },
    OpenWorkspaceFile {
        rel_path: String,
        line: Option<usize>,
    },
    CloseSettingsAndFocusComposer,
    ReloadMcpServers {
        server_id: Option<String>,
    },
    RecordRecentPr {
        repo_slug: String,
        pr_number: u64,
    },
    FocusComposer,
    PersistPreferences,
    PersistActiveSession,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<KernelEffect>() <= 64);

/// Minimal sink for buffering `KernelEffect` commands from synchronous callbacks or closures.
pub trait HostEffectSink {
    fn emit(&mut self, effect: KernelEffect);

    fn bump_epochs(&mut self, mask: u8) {
        self.emit(KernelEffect::BumpEpochs(mask));
    }

    fn push_toast(&mut self, kind: ToastKind, title: String, detail: Option<String>) {
        self.emit(KernelEffect::PushToast {
            kind,
            title,
            detail,
        });
    }
}

/// Base narrow host capability shared across all desktop sub-crates.
pub trait DesktopHost: HostEffectSink {
    fn shell(&self) -> &ShellSnapshot;

    fn active_workspace(&self) -> &Path {
        &self.shell().workspace_dir
    }
}

/// Narrow host capability contract for the extracted terminal / PTY drawer crate.
pub trait TerminalHost: DesktopHost {
    fn stage_terminal_triage_draft(&mut self, redacted_prompt: String) {
        self.emit(KernelEffect::StageComposerDraft {
            text: redacted_prompt,
            focus_composer: true,
        });
    }

    fn submit_terminal_triage(&mut self, redacted_prompt: String) {
        self.emit(KernelEffect::SubmitPrompt {
            prompt: redacted_prompt,
            focus_composer: true,
        });
    }

    fn open_compiler_file_ref(&mut self, rel_path: String, line: usize) {
        self.emit(KernelEffect::OpenWorkspaceFile {
            rel_path,
            line: Some(line),
        });
    }
}

/// Narrow host capability contract for the extracted diff review & PR workbench crate.
pub trait ReviewHost: DesktopHost {
    fn record_recent_pr(&mut self, repo_slug: &str, pr_number: u64) {
        self.emit(KernelEffect::RecordRecentPr {
            repo_slug: repo_slug.to_string(),
            pr_number,
        });
    }

    fn dispatch_ai_review(&mut self, diff_scope: String) {
        self.emit(KernelEffect::SubmitPrompt {
            prompt: diff_scope,
            focus_composer: true,
        });
    }

    fn open_review_file_preview(&mut self, rel_path: String, line: Option<usize>) {
        self.emit(KernelEffect::OpenWorkspaceFile { rel_path, line });
    }

    fn persist_preferences(&mut self) {
        self.emit(KernelEffect::PersistPreferences);
    }

    fn persist_active_session(&mut self) {
        self.emit(KernelEffect::PersistActiveSession);
    }
}

/// Narrow host capability contract for the extracted file browser, search & CDP preview crate.
pub trait WorkspaceToolsHost: DesktopHost {
    fn attach_dom_source_location(&mut self, rel_path: String, line: Option<usize>) {
        self.emit(KernelEffect::AttachFileLocation { rel_path, line });
    }

    fn open_workspace_file_preview(&mut self, rel_path: String, line: Option<usize>) {
        self.emit(KernelEffect::OpenWorkspaceFile { rel_path, line });
    }

    fn stage_workspace_prompt(&mut self, text: String) {
        self.emit(KernelEffect::StageComposerDraft {
            text,
            focus_composer: true,
        });
    }

    fn persist_active_session(&mut self) {
        self.emit(KernelEffect::PersistActiveSession);
    }
}

/// Narrow host capability contract for the extracted settings & guardrails crate.
pub trait SettingsHost: DesktopHost {
    fn close_settings_and_focus_composer(&mut self) {
        self.emit(KernelEffect::CloseSettingsAndFocusComposer);
    }

    fn reload_mcp_servers(&mut self) {
        self.emit(KernelEffect::ReloadMcpServers { server_id: None });
    }

    fn reload_mcp_server(&mut self, server_id: String) {
        self.emit(KernelEffect::ReloadMcpServers {
            server_id: Some(server_id),
        });
    }

    fn persist_preferences(&mut self) {
        self.emit(KernelEffect::PersistPreferences);
    }

    fn persist_active_session(&mut self) {
        self.emit(KernelEffect::PersistActiveSession);
    }
}

/// Narrow host capability contract for the extracted automations, skills & prompt templates crate.
pub trait WorkflowsHost: DesktopHost {
    fn stage_workflow_prompt(&mut self, text: String) {
        self.emit(KernelEffect::StageComposerDraft {
            text,
            focus_composer: true,
        });
    }

    fn submit_workflow_prompt(&mut self, prompt: String) {
        self.emit(KernelEffect::SubmitPrompt {
            prompt,
            focus_composer: true,
        });
    }

    fn persist_active_session(&mut self) {
        self.emit(KernelEffect::PersistActiveSession);
    }
}

/// Narrow host capability contract for the extracted sidebar, transcript & composer workbench crate.
pub trait WorkbenchHost: DesktopHost {
    fn stop_active_turn(&mut self, cx: &mut App);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epochs::{DOMAIN_COMPOSER, DOMAIN_REVIEW};
    use crate::widget_state_model::QuoteSourceKind;

    struct RecordingHost {
        snap: ShellSnapshot,
        effects: Vec<KernelEffect>,
    }

    impl HostEffectSink for RecordingHost {
        fn emit(&mut self, effect: KernelEffect) {
            self.effects.push(effect);
        }
    }

    impl DesktopHost for RecordingHost {
        fn shell(&self) -> &ShellSnapshot {
            &self.snap
        }
    }

    impl TerminalHost for RecordingHost {}
    impl WorkspaceToolsHost for RecordingHost {}
    impl SettingsHost for RecordingHost {}

    #[test]
    fn narrow_host_traits_buffer_effects_and_compute_shell_typography() {
        let snap = ShellSnapshot {
            workspace_dir: PathBuf::from("/tmp/demo-ws"),
            chinese: false,
            dark_mode: true,
            interface_font_px: 16,
            ..ShellSnapshot::default()
        };
        assert_eq!(snap.tr("设置", "Settings"), "Settings");
        assert_eq!(f32::from(snap.ui_text_px(14.0)), 16.0);
        assert_eq!(f32::from(snap.type_scale().title), 18.0);
        assert_eq!(snap.theme_colors().root_bg, ThemeColors::dark().root_bg);

        let mut host = RecordingHost {
            snap,
            effects: Vec::new(),
        };
        {
            let dyn_host: &mut dyn DesktopHost = &mut host;
            assert_eq!(dyn_host.active_workspace(), Path::new("/tmp/demo-ws"));
            dyn_host.bump_epochs(DOMAIN_REVIEW | DOMAIN_COMPOSER);
            dyn_host.push_toast(ToastKind::Success, "Saved".into(), None);
        }
        host.submit_terminal_triage("Diagnose exit 101".into());
        host.attach_dom_source_location("src/App.tsx".into(), Some(42));
        host.emit(KernelEffect::AttachQuoteChip(Box::new(ComposerQuoteChip {
            id: "q-1".into(),
            kind: QuoteSourceKind::FileLines,
            label: "src/lib.rs".into(),
            origin: "src/lib.rs".into(),
            line_range: Some((10, 20)),
            body: "fn demo() {}".into(),
        })));
        host.close_settings_and_focus_composer();
        host.reload_mcp_server("github-mcp".into());

        assert_eq!(host.effects.len(), 7);
        assert_eq!(
            host.effects[0],
            KernelEffect::BumpEpochs(DOMAIN_REVIEW | DOMAIN_COMPOSER)
        );
        assert!(matches!(
            &host.effects[2],
            KernelEffect::SubmitPrompt { prompt, focus_composer: true } if prompt == "Diagnose exit 101"
        ));
        assert!(matches!(
            &host.effects[3],
            KernelEffect::AttachFileLocation { rel_path, line: Some(42) } if rel_path == "src/App.tsx"
        ));
        assert_eq!(host.effects[5], KernelEffect::CloseSettingsAndFocusComposer);
        assert_eq!(
            host.effects[6],
            KernelEffect::ReloadMcpServers {
                server_id: Some("github-mcp".into())
            }
        );
    }
}
