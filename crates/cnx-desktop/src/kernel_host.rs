//! Stage 0 & Stage 1 bridge between `cnx-desktop` (`PiDesktopApp`) and `cnx-desktop-kernel`.
//!
//! Keeps `Entity<ShellKernel>` synchronized with the active shell state, provides a
//! zero-allocation `SplitDesktopHost` adapter for disjoint `&mut StateSlot` + `&mut dyn DesktopHost`
//! borrows, and flushes buffered `KernelEffect` commands atomically on the main UI thread.

use super::*;
use cnx_desktop_kernel::{
    DesktopHost, ExtensionStateSlots, HostEffectSink, KernelEffect, ShellKernel, ShellSnapshot,
    StateSlot, TerminalHost, WorkspaceToolsHost,
};

pub(crate) struct KernelBridgeState {
    pub(crate) shell_kernel: Entity<ShellKernel>,
    pub(crate) ext_slots: ExtensionStateSlots,
    pub(crate) pending_effects: Vec<KernelEffect>,
}

impl KernelBridgeState {
    pub(crate) fn new(initial: ShellSnapshot, cx: &mut Context<PiDesktopApp>) -> Self {
        let shell_kernel = cx.new(|_| ShellKernel::new(initial));
        Self {
            shell_kernel,
            ext_slots: ExtensionStateSlots::new(),
            pending_effects: Vec::new(),
        }
    }
}

/// Zero-allocation stack adapter projecting a read-only `ShellSnapshot` and mutable effect outbox
/// as a narrow `DesktopHost` / `TerminalHost` / `WorkspaceToolsHost` so domain slots can mutate
/// concurrently without aliasing `&mut PiDesktopApp`.
pub(crate) struct SplitDesktopHost<'a> {
    snapshot: &'a ShellSnapshot,
    effects: &'a mut Vec<KernelEffect>,
}

impl<'a> SplitDesktopHost<'a> {
    pub(crate) fn new(snapshot: &'a ShellSnapshot, effects: &'a mut Vec<KernelEffect>) -> Self {
        Self { snapshot, effects }
    }
}

impl HostEffectSink for SplitDesktopHost<'_> {
    fn emit(&mut self, effect: KernelEffect) {
        self.effects.push(effect);
    }
}

impl DesktopHost for SplitDesktopHost<'_> {
    fn shell(&self) -> &ShellSnapshot {
        self.snapshot
    }
}

impl TerminalHost for SplitDesktopHost<'_> {}
impl WorkspaceToolsHost for SplitDesktopHost<'_> {}

impl PiDesktopApp {
    pub(crate) fn build_shell_snapshot(&self, is_dark: bool) -> ShellSnapshot {
        ShellSnapshot {
            workspace_dir: self.active_workspace_dir(),
            package_scope: self.session.package_scope.clone(),
            active_session_id: self.session.id.clone(),
            chinese: self.language == Language::Chinese,
            theme_preference: self.theme_preference,
            dark_mode: is_dark,
            interface_font_px: self.preferences.ui_font_size_px,
            code_font_px: self.preferences.code_font_size_px,
            terminal_font_px: self.preferences.terminal_font_size_px,
            reduced_motion: self.preferences.reduced_motion,
            is_executing: self.is_executing,
            epochs: self.sub_views.epochs.get(),
        }
    }

    pub(crate) fn sync_shell_kernel(&self, cx: &mut Context<Self>) {
        let is_dark = Theme::global(cx).is_dark();
        let next = self.build_shell_snapshot(is_dark);
        self.kernel_bridge.shell_kernel.update(cx, |kernel, cx| {
            let _ = kernel.sync(next, cx);
        });
    }

    #[allow(dead_code)]
    pub(crate) fn shell_kernel(&self) -> &Entity<ShellKernel> {
        &self.kernel_bridge.shell_kernel
    }

    #[allow(dead_code)]
    pub(crate) fn enqueue_kernel_effect(&mut self, effect: KernelEffect) {
        self.kernel_bridge.pending_effects.push(effect);
    }

    /// Leases a typed `StateSlot` from `ext_slots` alongside a narrow `&mut dyn DesktopHost`
    /// and flushes any buffered `KernelEffect` commands once the closure completes.
    #[allow(dead_code)]
    pub(crate) fn lease_extension_slot_with_host<S: StateSlot, R>(
        &mut self,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut S, &mut dyn DesktopHost) -> R,
    ) -> Option<R> {
        let snapshot = self.build_shell_snapshot(Theme::global(cx).is_dark());
        let KernelBridgeState {
            ext_slots,
            pending_effects,
            ..
        } = &mut self.kernel_bridge;
        let out = ext_slots.lease::<S, R>(|slot_state, _remaining_slots| {
            let mut host = SplitDesktopHost::new(&snapshot, pending_effects);
            f(slot_state, &mut host)
        });
        if !self.kernel_bridge.pending_effects.is_empty() {
            self.flush_kernel_effects(window.as_deref_mut(), cx);
        }
        out
    }

    pub(crate) fn flush_kernel_effects(
        &mut self,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self.kernel_bridge.pending_effects.is_empty() {
            return;
        }
        let effects = std::mem::take(&mut self.kernel_bridge.pending_effects);
        let mut epoch_mask = 0u8;
        for effect in effects {
            match effect {
                KernelEffect::BumpEpochs(mask) => {
                    epoch_mask |= mask;
                }
                KernelEffect::PushToast {
                    kind,
                    title,
                    detail,
                } => {
                    self.push_toast(kind, title, detail, cx);
                }
                KernelEffect::AttachQuoteChip(chip) => {
                    self.attach_quote_chip(
                        chip.kind,
                        chip.label,
                        chip.origin,
                        chip.line_range,
                        chip.body,
                        window.as_deref_mut(),
                        cx,
                    );
                }
                KernelEffect::AttachFileLocation { rel_path, line } => {
                    let entry = match line {
                        Some(ln) if ln > 0 => format!("{rel_path}:{ln}"),
                        _ => rel_path,
                    };
                    let files = self
                        .draft_state
                        .draft_files
                        .entry(self.session.id.clone())
                        .or_default();
                    if !files.contains(&entry) {
                        files.push(entry);
                    }
                    epoch_mask |= cnx_desktop_kernel::DOMAIN_COMPOSER;
                }
                KernelEffect::SubmitPrompt {
                    prompt,
                    focus_composer,
                } => {
                    if focus_composer {
                        if let Some(win) = window.as_deref_mut() {
                            self.focus_composer(win, cx);
                        }
                    }
                    self.submit_prompt(prompt, cx);
                }
                KernelEffect::OpenWorkspaceFile { rel_path, line } => {
                    self.open_file_preview_with_line(rel_path, line, cx);
                }
                KernelEffect::FocusComposer => {
                    if let Some(win) = window.as_deref_mut() {
                        self.focus_composer(win, cx);
                    }
                }
                KernelEffect::PersistPreferences => {
                    self.schedule_save(cx);
                }
                KernelEffect::PersistActiveSession => {
                    self.persist_active_session();
                }
            }
        }
        if epoch_mask != 0 {
            self.notify_domains(epoch_mask, cx);
        } else {
            self.sync_shell_kernel(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SplitDesktopHost;
    use cnx_desktop_kernel::{
        DesktopHost, ExtensionStateSlots, HostEffectSink, KernelEffect, ShellSnapshot, StateSlot,
        WorkspaceToolsHost, DOMAIN_COMPOSER, DOMAIN_REVIEW,
    };
    use std::path::PathBuf;

    struct SamplePluginSlot {
        counter: usize,
    }

    impl StateSlot for SamplePluginSlot {
        const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
    }

    #[test]
    fn split_desktop_host_allows_concurrent_slot_mutation_and_effect_buffering() {
        let snap = ShellSnapshot {
            workspace_dir: PathBuf::from("/tmp/codex-native-kernel"),
            active_session_id: "sess-1".into(),
            chinese: true,
            ..ShellSnapshot::default()
        };
        let mut slots = ExtensionStateSlots::new();
        slots.insert(SamplePluginSlot { counter: 1 });
        let mut effects = Vec::new();

        let next_val = slots
            .lease::<SamplePluginSlot, _>(|slot, _| {
                slot.counter += 4;
                let mut host = SplitDesktopHost::new(&snap, &mut effects);
                assert_eq!(
                    host.active_workspace(),
                    std::path::Path::new("/tmp/codex-native-kernel")
                );
                host.bump_epochs(SamplePluginSlot::DOMAIN_MASK | DOMAIN_COMPOSER);
                host.attach_dom_source_location("crates/cnx-desktop/src/main.rs".into(), Some(88));
                slot.counter
            })
            .expect("leased sample slot");

        assert_eq!(next_val, 5);
        assert_eq!(slots.get::<SamplePluginSlot>().unwrap().counter, 5);
        assert_eq!(
            effects,
            vec![
                KernelEffect::BumpEpochs(DOMAIN_REVIEW | DOMAIN_COMPOSER),
                KernelEffect::AttachFileLocation {
                    rel_path: "crates/cnx-desktop/src/main.rs".into(),
                    line: Some(88),
                },
            ]
        );
    }
}
