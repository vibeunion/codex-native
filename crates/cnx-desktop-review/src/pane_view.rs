//! Independent GPUI entity sub-view (`ReviewPaneView`) for the right-hand Side-Pane Island
//! and detached side-pane window, gated by `DOMAIN_REVIEW` epochs via `ReviewPaneHost` and `ShellKernel`.

use cnx_desktop_kernel::{
    epochs::{should_wake_sub_view, DomainRenderEpochs},
    theme::ThemeColors,
    ShellKernel,
};
use gpui_kit::component::Theme;
use gpui_kit::gpui::{AnyElement, App, Context, Entity, IntoElement, Render, Window};
use std::time::{Duration, Instant};

/// Narrow view-level host contract implemented by the root shell entity so `ReviewPaneView`
/// can observe `DOMAIN_REVIEW` epoch bumps, record `SubViewKind::ReviewPane` telemetry,
/// lazily prepare tab inputs, and render the review pane without depending on `cnx-desktop`.
pub trait ReviewPaneHost: 'static {
    fn review_epoch_gate(&self) -> (bool, DomainRenderEpochs);
    fn record_review_wake_decision(&self, woke: bool);
    fn record_review_render_sample(&self, elapsed: Duration, now: Instant);
    fn prepare_review_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>)
    where
        Self: Sized;
    fn render_review_pane_frame(
        &mut self,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement
    where
        Self: Sized;
}

trait ErasedReviewSurface {
    fn render_frame(
        &self,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
    fn record_render_sample(&self, elapsed: Duration, now: Instant, cx: &App);
}

struct TypedReviewSurface<H: ReviewPaneHost> {
    host: Entity<H>,
}

impl<H: ReviewPaneHost> ErasedReviewSurface for TypedReviewSurface<H> {
    fn render_frame(
        &self,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.host.update(cx, |host, cx| {
            host.prepare_review_inputs(window, cx);
            host.render_review_pane_frame(colors, window, cx)
        })
    }

    fn record_render_sample(&self, elapsed: Duration, now: Instant, cx: &App) {
        self.host.read(cx).record_review_render_sample(elapsed, now);
    }
}

/// Independent GPUI entity sub-view for the right-hand Side-Pane Island (or detached side-pane window).
/// Pure transcript token streaming and PTY updates leave this view completely idle under domain gating.
pub struct ReviewPaneView {
    shell_kernel: Entity<ShellKernel>,
    surface: Box<dyn ErasedReviewSurface>,
    last_seen_epochs: (u64, u64),
}

impl ReviewPaneView {
    pub fn new<H: ReviewPaneHost>(
        host: Entity<H>,
        shell_kernel: Entity<ShellKernel>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (_, ep) = host.read(cx).review_epoch_gate();
        cx.observe(&host, |this, host, cx| {
            let (gate_active, cur) = host.read(cx).review_epoch_gate();
            let decision = should_wake_sub_view(
                gate_active,
                cur.root_broadcast,
                cur.review,
                &mut this.last_seen_epochs,
            );
            if gate_active {
                host.read(cx).record_review_wake_decision(decision);
            }
            if decision {
                cx.notify();
            }
        })
        .detach();
        Self {
            shell_kernel,
            surface: Box::new(TypedReviewSurface { host }),
            last_seen_epochs: (ep.root_broadcast, ep.review),
        }
    }

    pub fn shell_kernel(&self) -> &Entity<ShellKernel> {
        &self.shell_kernel
    }
}

impl Render for ReviewPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = Instant::now();
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let el = self.surface.render_frame(&colors, window, cx);
        let now = Instant::now();
        self.surface
            .record_render_sample(now.saturating_duration_since(t0), now, cx);
        el
    }
}
