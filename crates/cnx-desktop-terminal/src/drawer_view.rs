//! Independent GPUI entity sub-view (`TerminalDrawerView`) for the bottom PTY / command island
//! and detached terminal window, decoupled from `PiDesktopApp` via `TerminalDrawerHost` and `ShellKernel`.

use crate::terminal_split::effective_terminal_drawer_height;
use cnx_desktop_kernel::{
    epochs::{should_wake_sub_view, DomainRenderEpochs},
    theme::ThemeColors,
    ShellKernel,
};
use gpui_kit::component::{ActiveTheme, Theme};
use gpui_kit::gpui::{AnyElement, App, Context, Entity, IntoElement, Pixels, Render, Window};
use std::time::{Duration, Instant};

/// Narrow view-level host contract implemented by the root shell entity so `TerminalDrawerView`
/// can observe `DOMAIN_TERMINAL` epoch bumps, record `SubViewKind::TerminalDrawer` telemetry,
/// and render the terminal surface without depending on `cnx-desktop`.
pub trait TerminalDrawerHost: 'static {
    fn terminal_epoch_gate(&self) -> (bool, DomainRenderEpochs);
    fn record_terminal_wake_decision(&self, woke: bool);
    fn record_terminal_render_sample(&self, elapsed: Duration, now: Instant);
    fn terminal_drawer_layout(&self) -> (bool, u16);
    fn render_terminal_drawer_frame(
        &mut self,
        colors: &ThemeColors,
        fixed_height: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement
    where
        Self: Sized;
}

trait ErasedTerminalSurface {
    fn layout(&self, cx: &App) -> (bool, u16);
    fn render_frame(
        &self,
        colors: &ThemeColors,
        fixed_height: Option<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
    fn record_render_sample(&self, elapsed: Duration, now: Instant, cx: &App);
}

struct TypedTerminalSurface<H: TerminalDrawerHost> {
    host: Entity<H>,
}

impl<H: TerminalDrawerHost> ErasedTerminalSurface for TypedTerminalSurface<H> {
    fn layout(&self, cx: &App) -> (bool, u16) {
        self.host.read(cx).terminal_drawer_layout()
    }

    fn render_frame(
        &self,
        colors: &ThemeColors,
        fixed_height: Option<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.host.update(cx, |host, cx| {
            host.render_terminal_drawer_frame(colors, fixed_height, window, cx)
        })
    }

    fn record_render_sample(&self, elapsed: Duration, now: Instant, cx: &App) {
        self.host
            .read(cx)
            .record_terminal_render_sample(elapsed, now);
    }
}

/// Independent GPUI entity sub-view for the bottom PTY / command island (or detached terminal window).
/// High-frequency PTY polling notifies only this entity instead of waking the full root workbench.
pub struct TerminalDrawerView {
    shell_kernel: Entity<ShellKernel>,
    surface: Box<dyn ErasedTerminalSurface>,
    last_seen_epochs: (u64, u64),
}

impl TerminalDrawerView {
    pub fn new<H: TerminalDrawerHost>(
        host: Entity<H>,
        shell_kernel: Entity<ShellKernel>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (_, ep) = host.read(cx).terminal_epoch_gate();
        cx.observe(&host, |this, host, cx| {
            let (gate_active, cur) = host.read(cx).terminal_epoch_gate();
            let decision = should_wake_sub_view(
                gate_active,
                cur.root_broadcast,
                cur.terminal,
                &mut this.last_seen_epochs,
            );
            if gate_active {
                host.read(cx).record_terminal_wake_decision(decision);
            }
            if decision {
                cx.notify();
            }
        })
        .detach();
        Self {
            shell_kernel,
            surface: Box::new(TypedTerminalSurface { host }),
            last_seen_epochs: (ep.root_broadcast, ep.terminal),
        }
    }

    pub fn shell_kernel(&self) -> &Entity<ShellKernel> {
        &self.shell_kernel
    }
}

impl Render for TerminalDrawerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = Instant::now();
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let (detached, pref_h) = self.surface.layout(cx);
        let fixed_height = if detached {
            None
        } else {
            Some(effective_terminal_drawer_height(
                window.viewport_size().height,
                pref_h,
            ))
        };
        let el = self
            .surface
            .render_frame(&colors, fixed_height, window, cx);
        let now = Instant::now();
        self.surface
            .record_render_sample(now.saturating_duration_since(t0), now, cx);
        el
    }
}
