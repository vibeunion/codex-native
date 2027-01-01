use crate::i18n::Language;
use crate::review::{self, ReviewMode};
use crate::syntax::highlight_code_line_ranges;
use crate::theme::ThemeColors;
use crate::trajectory_model::{build_session_trajectory_entries, TrajectoryEntry, TrajectoryRole};
use cnx_runtime::{Message, Role};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, Theme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

/// Torn-off live workspace island kind (`SidePane` or `Terminal`).
/// While detached, the Main Window unmounts that island so stateful GPUI handles
/// (`ScrollHandle`, `ListState`, `FocusHandle`, `InputState`) live in strictly one window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetachedDockKind {
    SidePane,
    Terminal,
}

pub(crate) struct DetachedDockWindowView {
    app: Entity<crate::PiDesktopApp>,
    kind: DetachedDockKind,
    language: Language,
    docked_back: Rc<Cell<bool>>,
    _observer: Option<Subscription>,
}

impl DetachedDockWindowView {
    pub(crate) fn new(
        app: Entity<crate::PiDesktopApp>,
        kind: DetachedDockKind,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Self {
        let observer = cx.observe(&app, |_, _, cx| cx.notify());
        let docked_back = Rc::new(Cell::new(false));
        let release_flag = docked_back.clone();
        cx.on_release(move |this, cx| {
            if release_flag.get() {
                return;
            }
            this.app.update(cx, |main_app, cx| {
                match kind {
                    DetachedDockKind::SidePane => {
                        main_app.review_ui.side_pane_detached = false;
                    }
                    DetachedDockKind::Terminal => {
                        main_app.terminal_ui.terminal_detached = false;
                    }
                }
                main_app.schedule_save(cx);
                cx.notify();
            });
        })
        .detach();

        Self {
            app,
            kind,
            language,
            docked_back,
            _observer: Some(observer),
        }
    }

    fn schedule_safe_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._observer = None;
        let wh = window.window_handle();
        crate::diagnostics::record_window_lifecycle_event(
            "detached_dock_close",
            Some(format!("{:?}", wh.window_id())),
            format!("{:?}", self.kind),
        );
        cx.defer(move |app| {
            let _ = wh.update(app, |_, w, _| w.remove_window());
        });
    }

    fn dock_back_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.docked_back.set(true);
        self._observer = None;
        let kind = self.kind;
        self.app.update(cx, |main_app, cx| match kind {
            DetachedDockKind::SidePane => main_app.dock_back_side_pane(cx),
            DetachedDockKind::Terminal => main_app.dock_back_terminal(cx),
        });
        self.schedule_safe_window_close(window, cx);
    }
}

impl Render for DetachedDockWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // If main window triggered dock-back externally (e.g. via `/detach dock` or header toggle),
        // close this OS window cleanly on the next frame.
        let still_detached = {
            let app_ref = self.app.read(cx);
            match self.kind {
                DetachedDockKind::SidePane => app_ref.review_ui.side_pane_detached,
                DetachedDockKind::Terminal => app_ref.terminal_ui.terminal_detached,
            }
        };
        if !still_detached && !self.docked_back.get() {
            self.docked_back.set(true);
            self.schedule_safe_window_close(window, cx);
            return div().size_full().into_any_element();
        }

        let dark = Theme::global(cx).is_dark();
        let c = if dark {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let is_zh = self.language == Language::Chinese;
        let ws_name = {
            let ws = self.app.read(cx).active_workspace_dir();
            ws.file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| ws.display().to_string())
        };
        let (glyph, title) = match (self.kind, is_zh) {
            (DetachedDockKind::SidePane, true) => {
                (Glyph::PanelRightOpen, format!("独立检视工作台 · {ws_name}"))
            }
            (DetachedDockKind::SidePane, false) => (
                Glyph::PanelRightOpen,
                format!("Inspector Workbench · {ws_name}"),
            ),
            (DetachedDockKind::Terminal, true) => {
                (Glyph::SquareTerminal, format!("独立终端工作台 · {ws_name}"))
            }
            (DetachedDockKind::Terminal, false) => (
                Glyph::SquareTerminal,
                format!("Terminal Workbench · {ws_name}"),
            ),
        };

        let surface: AnyElement = match self.kind {
            DetachedDockKind::SidePane => {
                let sub = self.app.read(cx).sub_views.review_pane_view.clone();
                if let Some(view) = sub {
                    view.into_any_element()
                } else {
                    self.app
                        .update(cx, |app, cx| app.review_view_with_window(None, &c, cx))
                }
            }
            DetachedDockKind::Terminal => {
                let sub = self.app.read(cx).sub_views.terminal_view.clone();
                if let Some(view) = sub {
                    view.into_any_element()
                } else {
                    self.app.update(cx, |app, cx| {
                        app.sync_terminal_workspaces(cx);
                        app.terminal_drawer_surface(&c, None, cx)
                    })
                }
            }
        };

        let app_move = self.app.clone();
        let app_up = self.app.clone();
        let app_up_out = self.app.clone();

        div()
            .id("detached-dock-window-root")
            .key_context("Desktop")
            .v_flex()
            .size_full()
            .bg(rgb(c.root_bg))
            .font_family(crate::theme::UI_FONT_FAMILY)
            .text_color(rgb(c.text_primary))
            .on_action(cx.listener(
                |this, _: &crate::ui_primitives::ToggleDetachTerminal, window, cx| {
                    if this.kind == DetachedDockKind::Terminal {
                        this.dock_back_and_close(window, cx);
                    } else {
                        this.app
                            .update(cx, |app, cx| app.toggle_detach_terminal_action(cx));
                    }
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::ui_primitives::ToggleDetachReview, window, cx| {
                    if this.kind == DetachedDockKind::SidePane {
                        this.dock_back_and_close(window, cx);
                    } else {
                        this.app
                            .update(cx, |app, cx| app.toggle_detach_side_pane_action(cx));
                    }
                },
            ))
            .on_mouse_move(move |ev: &gpui::MouseMoveEvent, _window, cx| {
                app_move.update(cx, |app, cx| {
                    let _ = app.update_terminal_pane_splitter_drag(
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        ev.dragging(),
                        cx,
                    );
                });
            })
            .on_mouse_up(
                gpui::MouseButton::Left,
                move |_: &gpui::MouseUpEvent, _window, cx| {
                    app_up.update(cx, |app, cx| {
                        app.handle_workbench_splitter_mouse_up(cx);
                    });
                },
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                move |_: &gpui::MouseUpEvent, _window, cx| {
                    app_up_out.update(cx, |app, cx| {
                        app.handle_workbench_splitter_mouse_up(cx);
                    });
                },
            )
            .child(
                div()
                    .id("detached-dock-top-bar")
                    .h(px(38.))
                    .px_3()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.sidebar_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .window_control_area(gpui::WindowControlArea::Drag)
                            .child(Icon::new(glyph).size(px(13.5)))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .truncate()
                                    .child(title),
                            ),
                    )
                    .child(
                        Button::new("detached-dock-back-btn")
                            .secondary()
                            .xsmall()
                            .h(px(25.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .child(if is_zh {
                                "↙ 归位主窗口"
                            } else {
                                "↙ Dock Back"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dock_back_and_close(window, cx);
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().min_w_0().v_flex().child(surface))
            .into_any_element()
    }
}

fn popout_window_options(
    title: impl Into<SharedString>,
    win_size: Size<Pixels>,
    cx: &App,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, win_size, cx))),
        kind: gpui::WindowKind::Normal,
        focus: true,
        show: true,
        is_resizable: true,
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: cfg!(target_os = "macos").then(|| point(px(14.), px(14.))),
        }),
        ..Default::default()
    }
}

pub(crate) fn open_detached_dock_window(
    app: Entity<crate::PiDesktopApp>,
    kind: DetachedDockKind,
    language: Language,
    cx: &mut App,
) {
    let (win_size, win_title) = match (kind, language) {
        (DetachedDockKind::SidePane, Language::Chinese) => {
            (size(px(860.), px(720.)), "独立检视工作台")
        }
        (DetachedDockKind::SidePane, Language::English) => {
            (size(px(860.), px(720.)), "Inspector Workbench")
        }
        (DetachedDockKind::Terminal, Language::Chinese) => {
            (size(px(920.), px(560.)), "独立终端工作台")
        }
        (DetachedDockKind::Terminal, Language::English) => {
            (size(px(920.), px(560.)), "Terminal Workbench")
        }
    };
    let options = popout_window_options(win_title, win_size, cx);
    gpui_kit::open_window(options, cx, move |_, cx| {
        cx.new(|cx| DetachedDockWindowView::new(app, kind, language, cx))
    })
    .detach();
}

pub enum PopoutKind {
    Diff {
        workspace: PathBuf,
        mode: ReviewMode,
        snapshot: Option<review::ReviewSnapshot>,
        diff_version: u64,
        selected: Option<String>,
        loading: bool,
        error: Option<String>,
    },
    Thread {
        title: String,
        visible_messages: std::sync::Arc<Vec<Message>>,
        last_sig: Option<u64>,
        session_id: Option<String>,
        app: Option<WeakEntity<crate::PiDesktopApp>>,
        is_running: bool,
        _observer: Option<Subscription>,
    },
    Trajectory {
        title: String,
        entries: std::sync::Arc<Vec<TrajectoryEntry>>,
        role_filter: u8,
        expanded_keys: HashSet<String>,
        last_sig: Option<u64>,
        is_running: bool,
        _observer: Option<Subscription>,
    },
    FilePreview {
        workspace: PathBuf,
        rel_path: String,
        target_line: Option<usize>,
        lines: std::sync::Arc<Vec<String>>,
        content_version: u64,
        loading: bool,
        error: Option<String>,
    },
}

#[derive(Clone, Debug)]
enum PopoutDiffRow {
    HunkHeader(SharedString),
    Line {
        bg_rgba: u32,
        prefix: &'static str,
        text: SharedString,
        highlights: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)>,
    },
}

#[derive(Clone)]
struct CachedPopoutDiff {
    diff_version: u64,
    dark: bool,
    rows: std::sync::Arc<Vec<PopoutDiffRow>>,
}

type PopoutFileRow = (
    usize,
    SharedString,
    Vec<(std::ops::Range<usize>, gpui::HighlightStyle)>,
);

#[derive(Clone)]
struct CachedPopoutFile {
    content_version: u64,
    dark: bool,
    rows: std::sync::Arc<Vec<PopoutFileRow>>,
}

fn build_popout_diff_rows(
    selected_file: &str,
    diff_raw: &str,
    dark: bool,
) -> std::sync::Arc<Vec<PopoutDiffRow>> {
    let hunks = review::parse_unified_diff(diff_raw);
    let mut rows = Vec::new();
    for hunk in hunks {
        rows.push(PopoutDiffRow::HunkHeader(hunk.header.into()));
        for line in hunk.lines {
            let (bg_rgba, prefix) = match line.kind {
                review::DiffLineKind::Added => (0x16a34a20, "+"),
                review::DiffLineKind::Removed => (0xe0313120, "-"),
                review::DiffLineKind::Context => (0x00000000, " "),
            };
            let ranges = highlight_code_line_ranges(selected_file, &line.text, dark);
            let mut highlights = Vec::with_capacity(ranges.len());
            for (range, color_hex) in ranges {
                highlights.push((
                    range,
                    gpui::HighlightStyle {
                        color: Some(rgb(color_hex).into()),
                        ..gpui::HighlightStyle::default()
                    },
                ));
            }
            rows.push(PopoutDiffRow::Line {
                bg_rgba,
                prefix,
                text: line.text.into(),
                highlights,
            });
        }
    }
    std::sync::Arc::new(rows)
}

fn build_popout_file_rows(
    rel_path: &str,
    lines: &[String],
    dark: bool,
) -> std::sync::Arc<Vec<PopoutFileRow>> {
    let mut out = Vec::with_capacity(lines.len());
    for (idx, line) in lines.iter().enumerate() {
        let ranges = highlight_code_line_ranges(rel_path, line, dark);
        let mut highlights = Vec::with_capacity(ranges.len());
        for (range, color_hex) in ranges {
            highlights.push((
                range,
                gpui::HighlightStyle {
                    color: Some(rgb(color_hex).into()),
                    ..gpui::HighlightStyle::default()
                },
            ));
        }
        out.push((idx + 1, SharedString::from(line.clone()), highlights));
    }
    std::sync::Arc::new(out)
}

pub struct PopoutWindowView {
    kind: PopoutKind,
    language: Language,
    scroll: ScrollHandle,
    thread_list: gpui::ListState,
    thread_item_count: usize,
    diff_list: gpui::ListState,
    diff_cache: std::cell::RefCell<Option<CachedPopoutDiff>>,
    file_list: gpui::ListState,
    file_cache: std::cell::RefCell<Option<CachedPopoutFile>>,
}

impl PopoutWindowView {
    pub fn new_diff(workspace: PathBuf, language: Language, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            kind: PopoutKind::Diff {
                workspace,
                mode: ReviewMode::Unstaged,
                snapshot: None,
                diff_version: 0,
                selected: None,
                loading: true,
                error: None,
            },
            language,
            scroll: ScrollHandle::new(),
            thread_list: gpui::ListState::new(0, gpui::ListAlignment::Bottom, px(240.)),
            thread_item_count: 0,
            diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            diff_cache: std::cell::RefCell::new(None),
            file_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            file_cache: std::cell::RefCell::new(None),
        };
        view.refresh_diff(cx);
        view
    }

    pub fn new_thread(title: String, messages: Vec<Message>, language: Language) -> Self {
        let visible_messages: std::sync::Arc<Vec<Message>> = std::sync::Arc::new(
            messages
                .into_iter()
                .filter(|m| m.role != Role::System)
                .collect(),
        );
        let count = visible_messages.len();
        Self {
            kind: PopoutKind::Thread {
                title,
                visible_messages,
                last_sig: None,
                session_id: None,
                app: None,
                is_running: false,
                _observer: None,
            },
            language,
            scroll: ScrollHandle::new(),
            thread_list: gpui::ListState::new(count, gpui::ListAlignment::Bottom, px(240.)),
            thread_item_count: count,
            diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            diff_cache: std::cell::RefCell::new(None),
            file_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            file_cache: std::cell::RefCell::new(None),
        }
    }

    /// Zero-polling live thread companion window driven directly by `cx.observe(&app_entity, ...)`.
    pub fn new_thread_live(
        app: WeakEntity<crate::PiDesktopApp>,
        session_id: String,
        title: String,
        messages: Vec<Message>,
        is_running: bool,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Self {
        let sid_obs = session_id.clone();
        let observer = app.upgrade().map(|app_ent| {
            cx.observe(&app_ent, move |this, app_ent, cx| {
                let app_ref = app_ent.read(cx);
                let next_sig = app_ref.live_thread_signature(&sid_obs);
                if let PopoutKind::Thread {
                    title,
                    visible_messages,
                    last_sig,
                    is_running,
                    ..
                } = &mut this.kind
                {
                    if next_sig.is_some() && next_sig == *last_sig {
                        return;
                    }
                    *last_sig = next_sig;
                    if let Some((next_title, next_msgs, next_running)) =
                        app_ref.live_thread_snapshot(&sid_obs)
                    {
                        *title = next_title;
                        *visible_messages = std::sync::Arc::new(
                            next_msgs
                                .into_iter()
                                .filter(|m| m.role != Role::System)
                                .collect(),
                        );
                        *is_running = next_running;
                        cx.notify();
                    }
                }
            })
        });
        let visible_messages: std::sync::Arc<Vec<Message>> = std::sync::Arc::new(
            messages
                .into_iter()
                .filter(|m| m.role != Role::System)
                .collect(),
        );
        let initial_count = visible_messages.len();
        Self {
            kind: PopoutKind::Thread {
                title,
                visible_messages,
                last_sig: None,
                session_id: Some(session_id),
                app: Some(app),
                is_running,
                _observer: observer,
            },
            language,
            scroll: ScrollHandle::new(),
            thread_list: gpui::ListState::new(initial_count, gpui::ListAlignment::Bottom, px(240.)),
            thread_item_count: initial_count,
            diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            diff_cache: std::cell::RefCell::new(None),
            file_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            file_cache: std::cell::RefCell::new(None),
        }
    }

    /// Zero-polling live 6-color Model Trajectory companion window (`cx.observe`).
    pub(crate) fn new_trajectory_live(
        app: WeakEntity<crate::PiDesktopApp>,
        session_id: String,
        initial_role_filter: u8,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Self {
        let (init_title, init_entries, init_running, init_sig) = if let Some(ent) = app.upgrade() {
            let app_ref = ent.read(cx);
            let sig = app_ref.live_thread_signature(&session_id);
            if let Some((t, msgs, running)) = app_ref.live_thread_snapshot(&session_id) {
                (
                    t,
                    std::sync::Arc::new(build_session_trajectory_entries(&msgs, None)),
                    running,
                    sig,
                )
            } else {
                (
                    app_ref.session.title.clone(),
                    std::sync::Arc::new(build_session_trajectory_entries(
                        &app_ref.session.messages,
                        None,
                    )),
                    app_ref.is_executing,
                    sig,
                )
            }
        } else {
            (
                String::from("Trajectory"),
                std::sync::Arc::new(Vec::new()),
                false,
                None,
            )
        };

        let sid_obs = session_id;
        let observer = app.upgrade().map(|app_ent| {
            cx.observe(&app_ent, move |this, app_ent, cx| {
                let app_ref = app_ent.read(cx);
                let next_sig = app_ref.live_thread_signature(&sid_obs);
                if let PopoutKind::Trajectory {
                    title,
                    entries,
                    last_sig,
                    is_running,
                    ..
                } = &mut this.kind
                {
                    if next_sig.is_some() && next_sig == *last_sig {
                        return;
                    }
                    *last_sig = next_sig;
                    if let Some((next_title, next_msgs, next_running)) =
                        app_ref.live_thread_snapshot(&sid_obs)
                    {
                        *title = next_title;
                        *entries =
                            std::sync::Arc::new(build_session_trajectory_entries(&next_msgs, None));
                        *is_running = next_running;
                        cx.notify();
                    }
                }
            })
        });

        Self {
            kind: PopoutKind::Trajectory {
                title: init_title,
                entries: init_entries,
                role_filter: initial_role_filter,
                expanded_keys: HashSet::new(),
                last_sig: init_sig,
                is_running: init_running,
                _observer: observer,
            },
            language,
            scroll: ScrollHandle::new(),
            thread_list: gpui::ListState::new(0, gpui::ListAlignment::Bottom, px(240.)),
            thread_item_count: 0,
            diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            diff_cache: std::cell::RefCell::new(None),
            file_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            file_cache: std::cell::RefCell::new(None),
        }
    }

    pub(crate) fn new_file_preview(
        workspace: PathBuf,
        rel_path: String,
        target_line: Option<usize>,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            kind: PopoutKind::FilePreview {
                workspace,
                rel_path,
                target_line,
                lines: std::sync::Arc::new(Vec::new()),
                content_version: 0,
                loading: true,
                error: None,
            },
            language,
            scroll: ScrollHandle::new(),
            thread_list: gpui::ListState::new(0, gpui::ListAlignment::Bottom, px(240.)),
            thread_item_count: 0,
            diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            diff_cache: std::cell::RefCell::new(None),
            file_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            file_cache: std::cell::RefCell::new(None),
        };
        view.refresh_file_preview(cx);
        view
    }

    fn refresh_file_preview(&mut self, cx: &mut Context<Self>) {
        let PopoutKind::FilePreview {
            workspace,
            rel_path,
            loading,
            error,
            ..
        } = &mut self.kind
        else {
            return;
        };
        *loading = true;
        *error = None;
        let ws = workspace.clone();
        let rel = rel_path.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { crate::file_browser::read_preview_file(&ws, &rel, 512 * 1024) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let PopoutKind::FilePreview {
                    lines,
                    content_version,
                    target_line,
                    loading,
                    error,
                    ..
                } = &mut this.kind
                {
                    *loading = false;
                    match res {
                        Ok(text) => {
                            let split: Vec<String> = text.lines().map(str::to_string).collect();
                            let count = split.len();
                            *lines = std::sync::Arc::new(split);
                            *content_version = content_version.wrapping_add(1);
                            this.file_list.reset(count);
                            if let Some(ln) = *target_line {
                                if count > 0 {
                                    this.file_list
                                        .scroll_to_reveal_item(ln.saturating_sub(1).min(count - 1));
                                }
                            }
                        }
                        Err(e) => *error = Some(e.to_string()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_diff(&mut self, cx: &mut Context<Self>) {
        let PopoutKind::Diff {
            workspace,
            mode,
            selected,
            loading,
            error,
            ..
        } = &mut self.kind
        else {
            return;
        };
        *loading = true;
        *error = None;
        let ws = workspace.clone();
        let m = *mode;
        let sel = selected.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    crate::shared_desktop_runtime().block_on(review::snapshot(&ws, m, sel))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let PopoutKind::Diff {
                    snapshot,
                    diff_version,
                    selected,
                    loading,
                    error,
                    ..
                } = &mut this.kind
                {
                    *loading = false;
                    match res {
                        Ok(snap) => {
                            *selected = snap.selected.clone();
                            *snapshot = Some(snap);
                            *diff_version = diff_version.wrapping_add(1);
                        }
                        Err(e) => *error = Some(e.to_string()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for PopoutWindowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = Theme::global(cx).is_dark();
        let c = if dark {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let is_zh = self.language == Language::Chinese;

        match &self.kind {
            PopoutKind::Thread {
                title,
                visible_messages,
                session_id,
                app,
                is_running,
                ..
            } => {
                let visible_msgs = std::sync::Arc::clone(visible_messages);
                let count = visible_msgs.len();
                let title_str = title.clone();
                let running_now = *is_running;
                let stop_app = app.clone();
                let stop_sid = session_id.clone();
                if self.thread_item_count != count {
                    self.thread_item_count = count;
                    self.thread_list.reset(count);
                }

                div()
                    .v_flex()
                    .size_full()
                    .bg(rgb(c.root_bg))
                    .text_color(rgb(c.text_primary))
                    .child(
                        div()
                            .h(px(44.))
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_1()
                                    .h_full()
                                    .min_w_0()
                                    .window_control_area(gpui::WindowControlArea::Drag)
                                    .child(Icon::new(Glyph::MessageSquare).size(px(15.)))
                                    .child(div().font_semibold().truncate().child(title_str))
                                    .when(running_now, |row| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded_full()
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(11.))
                                                .text_color(rgb(c.accent_green))
                                                .child(if is_zh { "运行中" } else { "Running" }),
                                        )
                                    }),
                            )
                            .when(running_now, |hdr| {
                                if let (Some(app_ref), Some(sid)) =
                                    (stop_app.clone(), stop_sid.clone())
                                {
                                    hdr.child(
                                        Button::new("popout-stop-run")
                                            .secondary()
                                            .small()
                                            .child(if is_zh { "停止运行" } else { "Stop Run" })
                                            .on_click(move |_, _, cx| {
                                                let _ = app_ref.update(cx, |this, cx| {
                                                    this.stop_session_run(&sid, cx);
                                                });
                                            }),
                                    )
                                } else {
                                    hdr
                                }
                            }),
                    )
                    .child(
                        div()
                            .id("popout-thread-scroll")
                            .flex_1()
                            .min_h_0()
                            .p_4()
                            .v_flex()
                            .child(
                                gpui::list(self.thread_list.clone(), move |ix, _window, _cx| {
                                    let Some(m) = visible_msgs.get(ix) else {
                                        return div().into_any_element();
                                    };
                                    let role_label = match m.role {
                                        Role::User => {
                                            if is_zh {
                                                "用户"
                                            } else {
                                                "User"
                                            }
                                        }
                                        Role::Assistant => "Assistant",
                                        Role::Tool => "Tool",
                                        Role::System => "System",
                                    };
                                    div()
                                        .pb_3()
                                        .child(
                                            div()
                                                .v_flex()
                                                .gap_1()
                                                .p_3()
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgba(c.card_border))
                                                .bg(if m.role == Role::User {
                                                    rgba(c.card_user_bg)
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_semibold()
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(role_label),
                                                )
                                                .child(gpui_kit::base::SelectableText::new(
                                                    format!("popout-msg-{}", m.id),
                                                    m.content.clone(),
                                                )),
                                        )
                                        .into_any_element()
                                })
                                .flex_1()
                                .size_full(),
                            ),
                    )
            }
            PopoutKind::Trajectory {
                title,
                entries,
                role_filter,
                expanded_keys,
                is_running,
                ..
            } => {
                let active_rf = *role_filter;
                let running_now = *is_running;
                let title_str = title.clone();
                let total_tokens: usize = entries.iter().map(|e| e.estimated_tokens).sum();
                let filtered: Vec<TrajectoryEntry> = entries
                    .iter()
                    .filter(|e| active_rf == 0 || e.role.filter_code() == active_rf)
                    .cloned()
                    .collect();
                let expanded_snapshot = expanded_keys.clone();

                div()
                    .v_flex()
                    .size_full()
                    .bg(rgb(c.root_bg))
                    .text_color(rgb(c.text_primary))
                    .child(
                        div()
                            .h(px(44.))
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_1()
                                    .h_full()
                                    .min_w_0()
                                    .window_control_area(gpui::WindowControlArea::Drag)
                                    .child(Icon::new(Glyph::Workflow).size(px(14.)))
                                    .child(div().font_semibold().truncate().child(format!(
                                        "{} · {}",
                                        if is_zh { "模型轨迹" } else { "Trajectory" },
                                        title_str
                                    )))
                                    .when(running_now, |row| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded_full()
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.5))
                                                .text_color(rgb(c.accent_green))
                                                .child(if is_zh { "实时" } else { "LIVE" }),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!(
                                        "{} steps · ~{} tok",
                                        filtered.len(),
                                        total_tokens
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .px_4()
                            .py(px(6.))
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("popout-traj-rf-all")
                                    .ghost()
                                    .xsmall()
                                    .selected(active_rf == 0)
                                    .child(if is_zh { "全部" } else { "All" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let PopoutKind::Trajectory { role_filter, .. } =
                                            &mut this.kind
                                        {
                                            *role_filter = 0;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .children(TrajectoryRole::ALL.into_iter().map(|role| {
                                let code = role.filter_code();
                                let accent = role.accent_rgb(dark);
                                Button::new(format!("popout-traj-rf-{code}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(active_rf == code)
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .size(px(6.))
                                                    .rounded(px(999.))
                                                    .bg(rgb(accent)),
                                            )
                                            .child(role.label(is_zh)),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let PopoutKind::Trajectory { role_filter, .. } =
                                            &mut this.kind
                                        {
                                            *role_filter =
                                                if *role_filter == code { 0 } else { code };
                                            cx.notify();
                                        }
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .id("popout-trajectory-scroll")
                            .flex_1()
                            .min_h_0()
                            .p_3()
                            .v_flex()
                            .gap_2()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(filtered.into_iter().map(|entry| {
                                let key = entry.key.clone();
                                let is_exp = expanded_snapshot.contains(&key);
                                let accent = entry.role.accent_rgb(dark);
                                let surface_tint = entry.role.surface_tint_rgba(dark);
                                let border_tint = entry.role.border_tint_rgba(dark);
                                div()
                                    .id(SharedString::from(format!("pop-traj-card-{}", entry.key)))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgba(border_tint))
                                    .bg(rgba(surface_tint))
                                    .p_2p5()
                                    .v_flex()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let PopoutKind::Trajectory { expanded_keys, .. } =
                                            &mut this.kind
                                        {
                                            if !expanded_keys.remove(&key) {
                                                expanded_keys.insert(key.clone());
                                            }
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded(px(4.))
                                                            .border_1()
                                                            .border_color(rgba(border_tint))
                                                            .text_size(px(10.5))
                                                            .font_semibold()
                                                            .text_color(rgb(accent))
                                                            .child(format!(
                                                                "#{} {}",
                                                                entry.step_index,
                                                                entry.role.label(is_zh)
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .font_semibold()
                                                            .truncate()
                                                            .child(entry.title),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(format!(
                                                        "~{} tok",
                                                        entry.estimated_tokens
                                                    )),
                                            ),
                                    )
                                    .when(!entry.summary.is_empty(), |card| {
                                        card.child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(entry.summary),
                                        )
                                    })
                                    .when(is_exp && !entry.payload.is_empty(), |card| {
                                        card.child(
                                            div()
                                                .mt_1()
                                                .p_2()
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(rgba(c.card_border))
                                                .bg(rgb(c.root_bg))
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(11.5))
                                                .child(gpui_kit::base::SelectableText::new(
                                                    format!("pop-traj-payload-{}", entry.key),
                                                    entry.payload,
                                                )),
                                        )
                                    })
                            })),
                    )
            }
            PopoutKind::FilePreview {
                rel_path,
                target_line,
                lines,
                content_version,
                loading,
                error,
                ..
            } => {
                let rel_clone = rel_path.clone();
                let focus_ln = *target_line;
                let rows = {
                    let mut cache = self.file_cache.borrow_mut();
                    let hit = cache.as_ref().is_some_and(|cached| {
                        cached.content_version == *content_version && cached.dark == dark
                    });
                    if hit {
                        cache.as_ref().unwrap().rows.clone()
                    } else {
                        let built = build_popout_file_rows(&rel_clone, lines, dark);
                        *cache = Some(CachedPopoutFile {
                            content_version: *content_version,
                            dark,
                            rows: built.clone(),
                        });
                        built
                    }
                };
                let subtle = c.foreground_subtle;
                let highlight_bg = c.selected;

                div()
                    .v_flex()
                    .size_full()
                    .bg(rgb(c.root_bg))
                    .text_color(rgb(c.text_primary))
                    .child(
                        div()
                            .h(px(44.))
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_1()
                                    .h_full()
                                    .min_w_0()
                                    .window_control_area(gpui::WindowControlArea::Drag)
                                    .child(crate::brand_icons::file_type_icon(
                                        &rel_clone, 14., dark,
                                    ))
                                    .child(div().font_semibold().truncate().child(
                                        match focus_ln {
                                            Some(ln) => format!("{rel_clone}:{ln}"),
                                            None => rel_clone.clone(),
                                        },
                                    )),
                            )
                            .child(
                                Button::new("popout-file-refresh")
                                    .ghost()
                                    .small()
                                    .icon(Glyph::RefreshCw)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_file_preview(cx);
                                    })),
                            ),
                    )
                    .when(*loading, |d| {
                        d.child(div().p_4().child(if is_zh {
                            "加载中..."
                        } else {
                            "Loading..."
                        }))
                    })
                    .when_some(error.clone(), |d, err| {
                        d.child(div().p_4().text_color(rgb(c.workflow_error)).child(err))
                    })
                    .child(
                        div()
                            .id("popout-file-scroll")
                            .flex_1()
                            .min_h_0()
                            .p_3()
                            .v_flex()
                            .child(
                                gpui::list(self.file_list.clone(), move |idx, _window, cx| {
                                    let Some((ln, txt, hl)) = rows.get(idx) else {
                                        return div().into_any_element();
                                    };
                                    let is_target = focus_ln == Some(*ln);
                                    div()
                                        .h_flex()
                                        .px_2()
                                        .py(px(1.))
                                        .when(is_target, |r| {
                                            r.bg(rgba(highlight_bg)).rounded(px(4.))
                                        })
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(12.5))
                                        .child(
                                            div()
                                                .w(px(46.))
                                                .flex_shrink_0()
                                                .text_color(rgba(subtle))
                                                .child(format!("{ln:>4} ")),
                                        )
                                        .child(
                                            gpui::StyledText::new(txt.clone())
                                                .with_highlights(hl.iter().cloned()),
                                        )
                                        .into_any_element()
                                })
                                .flex_1()
                                .size_full(),
                            ),
                    )
            }
            PopoutKind::Diff {
                workspace,
                mode,
                snapshot,
                diff_version,
                loading,
                error,
                ..
            } => {
                let current_mode = *mode;
                let files: &[String] = snapshot.as_ref().map(|s| s.files.as_slice()).unwrap_or(&[]);
                let selected_file = snapshot
                    .as_ref()
                    .and_then(|s| s.selected.as_deref())
                    .unwrap_or("");
                let (rows, cache_reset_needed) = {
                    let mut cache = self.diff_cache.borrow_mut();
                    let hit = cache.as_ref().is_some_and(|cached| {
                        cached.diff_version == *diff_version && cached.dark == dark
                    });
                    if hit {
                        (cache.as_ref().unwrap().rows.clone(), false)
                    } else {
                        let diff_raw = snapshot.as_ref().map(|s| s.diff.as_str()).unwrap_or("");
                        let built = build_popout_diff_rows(selected_file, diff_raw, dark);
                        *cache = Some(CachedPopoutDiff {
                            diff_version: *diff_version,
                            dark,
                            rows: built.clone(),
                        });
                        (built, true)
                    }
                };
                if cache_reset_needed {
                    self.diff_list.reset(rows.len());
                }

                div()
                    .v_flex()
                    .size_full()
                    .bg(rgb(c.root_bg))
                    .text_color(rgb(c.text_primary))
                    .child(
                        div()
                            .h(px(46.))
                            .px_4()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_semibold()
                                    .truncate()
                                    .window_control_area(gpui::WindowControlArea::Drag)
                                    .child(format!("Diff — {}", workspace.display())),
                            )
                            .child(
                                div()
                                    .h_full()
                                    .flex_1()
                                    .window_control_area(gpui::WindowControlArea::Drag),
                            )
                            .children(
                                [
                                    (
                                        ReviewMode::Unstaged,
                                        if is_zh { "未暂存" } else { "Unstaged" },
                                    ),
                                    (ReviewMode::Staged, if is_zh { "已暂存" } else { "Staged" }),
                                    (
                                        ReviewMode::Branch,
                                        if is_zh { "分支差异" } else { "Branch" },
                                    ),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(idx, (m, lbl))| {
                                    Button::new(format!("popout-mode-{idx}"))
                                        .ghost()
                                        .small()
                                        .selected(current_mode == m)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let PopoutKind::Diff { mode, selected, .. } =
                                                &mut this.kind
                                            {
                                                *mode = m;
                                                *selected = None;
                                                this.refresh_diff(cx);
                                            }
                                        }))
                                }),
                            )
                            .child(
                                Button::new("popout-refresh")
                                    .ghost()
                                    .small()
                                    .icon(Glyph::RefreshCw)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_diff(cx);
                                    })),
                            ),
                    )
                    .when(*loading, |d| {
                        d.child(div().p_4().child(if is_zh {
                            "加载中..."
                        } else {
                            "Loading..."
                        }))
                    })
                    .when_some(error.clone(), |d, err| {
                        d.child(div().p_4().text_color(rgb(c.workflow_error)).child(err))
                    })
                    .child(
                        div()
                            .h_flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .w(px(220.))
                                    .h_full()
                                    .border_r_1()
                                    .border_color(rgba(c.card_border))
                                    .p_2()
                                    .v_flex()
                                    .gap_1()
                                    .children(files.iter().map(|f| {
                                        let sel = f.clone();
                                        let is_sel = selected_file == f;
                                        Button::new(format!("popout-f-{f}"))
                                            .ghost()
                                            .small()
                                            .justify_start()
                                            .selected(is_sel)
                                            .child(div().truncate().child(f.clone()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let PopoutKind::Diff { selected, .. } =
                                                    &mut this.kind
                                                {
                                                    *selected = Some(sel.clone());
                                                    this.refresh_diff(cx);
                                                }
                                            }))
                                    })),
                            )
                            .child(
                                div()
                                    .id("popout-diff-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .p_3()
                                    .v_flex()
                                    .when(rows.is_empty(), |col| {
                                        let raw_text = snapshot
                                            .as_ref()
                                            .map(|s| s.diff.clone())
                                            .unwrap_or_default();
                                        col.overflow_y_scroll().track_scroll(&self.scroll).child(
                                            gpui_kit::base::SelectableText::new(
                                                "popout-diff-raw",
                                                raw_text,
                                            ),
                                        )
                                    })
                                    .when(!rows.is_empty(), |col| {
                                        let rows_arc = rows.clone();
                                        let card_user_bg = c.card_user_bg;
                                        let card_border = c.card_border;
                                        let text_secondary = c.foreground_subtle;
                                        col.child(
                                            gpui::list(
                                                self.diff_list.clone(),
                                                move |idx, _window, cx| {
                                                    let Some(row) = rows_arc.get(idx) else {
                                                        return div().into_any_element();
                                                    };
                                                    match row {
                                                        PopoutDiffRow::HunkHeader(header) => div()
                                                            .px_2()
                                                            .py_1()
                                                            .mt_2()
                                                            .rounded_t(px(6.))
                                                            .border_1()
                                                            .border_color(rgba(card_border))
                                                            .bg(rgba(card_user_bg))
                                                            .text_size(px(11.))
                                                            .text_color(rgb(text_secondary))
                                                            .child(header.clone())
                                                            .into_any_element(),
                                                        PopoutDiffRow::Line {
                                                            bg_rgba,
                                                            prefix,
                                                            text,
                                                            highlights,
                                                        } => div()
                                                            .h_flex()
                                                            .px_2()
                                                            .border_x_1()
                                                            .border_color(rgba(card_border))
                                                            .bg(rgba(*bg_rgba))
                                                            .font_family(
                                                                cx.theme().mono_font_family.clone(),
                                                            )
                                                            .text_size(px(12.))
                                                            .child(div().w(px(14.)).child(*prefix))
                                                            .child(
                                                                gpui::StyledText::new(text.clone())
                                                                    .with_highlights(
                                                                        highlights.iter().cloned(),
                                                                    ),
                                                            )
                                                            .into_any_element(),
                                                    }
                                                },
                                            )
                                            .flex_1()
                                            .size_full(),
                                        )
                                    }),
                            ),
                    )
            }
        }
    }
}

pub fn open_popout_diff(workspace: PathBuf, language: Language, cx: &mut App) {
    let options = popout_window_options(
        format!("Diff — {}", workspace.display()),
        size(px(960.), px(680.)),
        cx,
    );
    gpui_kit::open_window(options, cx, move |_, cx| {
        cx.new(|cx| PopoutWindowView::new_diff(workspace, language, cx))
    })
    .detach();
}

pub fn open_popout_thread(title: String, messages: Vec<Message>, language: Language, cx: &mut App) {
    let options = popout_window_options(title.clone(), size(px(760.), px(640.)), cx);
    gpui_kit::open_window(options, cx, move |_, cx| {
        cx.new(|_| PopoutWindowView::new_thread(title, messages, language))
    })
    .detach();
}

pub fn open_popout_thread_live(
    app: WeakEntity<crate::PiDesktopApp>,
    session_id: String,
    title: String,
    messages: Vec<Message>,
    is_running: bool,
    language: Language,
    cx: &mut App,
) {
    let options = popout_window_options(title.clone(), size(px(760.), px(640.)), cx);
    gpui_kit::open_window(options, cx, move |_, cx| {
        cx.new(|cx| {
            PopoutWindowView::new_thread_live(
                app, session_id, title, messages, is_running, language, cx,
            )
        })
    })
    .detach();
}

pub(crate) fn open_popout_trajectory_live(
    app: WeakEntity<crate::PiDesktopApp>,
    session_id: String,
    initial_role_filter: u8,
    language: Language,
    cx: &mut App,
) {
    let win_title = match language {
        Language::Chinese => "模型轨迹",
        Language::English => "Model Trajectory",
    };
    let options = popout_window_options(win_title, size(px(820.), px(680.)), cx);
    gpui_kit::open_window(options, cx, move |_, cx| {
        cx.new(|cx| {
            PopoutWindowView::new_trajectory_live(
                app,
                session_id,
                initial_role_filter,
                language,
                cx,
            )
        })
    })
    .detach();
}

pub(crate) fn open_popout_file_preview(
    workspace: PathBuf,
    rel_path: String,
    target_line: Option<usize>,
    language: Language,
    cx: &mut App,
) {
    let options = popout_window_options(rel_path.clone(), size(px(860.), px(660.)), cx);
    gpui_kit::open_window(options, cx, move |_, cx| {
        cx.new(|cx| {
            PopoutWindowView::new_file_preview(workspace, rel_path, target_line, language, cx)
        })
    })
    .detach();
}

pub struct QuickAskView {
    app: WeakEntity<crate::PiDesktopApp>,
    language: Language,
    input: Entity<InputState>,
    attached_files: Vec<String>,
    attached_skills: Vec<String>,
    attached_images: Vec<cnx_runtime::ImageAttachment>,
    appshot_busy: bool,
    notice: String,
    _sub: Option<Subscription>,
}

fn detect_quick_ask_trigger(val: &str) -> Option<(char, usize, String)> {
    let last_ws = val
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map(|(idx, ch)| idx + ch.len_utf8())
        .unwrap_or(0);
    let tok = val.get(last_ws..)?;
    let first = tok.chars().next()?;
    if (first == '@' || first == '$') && !tok[first.len_utf8()..].contains(char::is_whitespace) {
        Some((first, last_ws, tok[first.len_utf8()..].to_lowercase()))
    } else {
        None
    }
}

impl QuickAskView {
    pub fn new(
        app: WeakEntity<crate::PiDesktopApp>,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let _ = app.update(cx, |main_app, cx| {
            main_app.ensure_workspace_files_loaded(cx);
        });
        let ph = match language {
            Language::Chinese => "快速提问（支持 @文件、$技能，Enter 发送）...",
            Language::English => "Quick Ask Codex (@file, $skill, Enter to send)...",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let sub = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.submit(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        input.update(cx, |state, cx| {
            state.focus(window, cx);
        });
        Self {
            app,
            language,
            input,
            attached_files: Vec::new(),
            attached_skills: Vec::new(),
            attached_images: Vec::new(),
            appshot_busy: false,
            notice: String::new(),
            _sub: Some(sub),
        }
    }

    fn apply_autocomplete_token(
        &mut self,
        trigger: char,
        token_start: usize,
        value_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.input.read(cx).value().to_string();
        let prefix = if token_start <= current.len() && current.is_char_boundary(token_start) {
            &current[..token_start]
        } else {
            current.as_str()
        };
        let next_val = prefix.to_string();
        self.input.update(cx, |s, cx| {
            s.set_value(next_val, window, cx);
            s.focus(window, cx);
        });
        if trigger == '@' {
            if !self.attached_files.contains(&value_id) {
                self.attached_files.push(value_id);
            }
        } else if trigger == '$' && !self.attached_skills.contains(&value_id) {
            self.attached_skills.push(value_id);
        }
        cx.notify();
    }

    fn capture_appshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.appshot_busy {
            return;
        }
        self.appshot_busy = true;
        self.notice = match self.language {
            Language::Chinese => "请点击目标应用窗口（按 Esc 取消）…".into(),
            Language::English => "Click target window (press Esc to cancel)…".into(),
        };
        cx.notify();
        let win_handle = window.window_handle();
        let worker = crate::shared_desktop_runtime()
            .spawn_blocking(crate::screenshot_capture::capture_window_appshot);
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.appshot_busy = false;
                    match res {
                        Ok(Ok(Some(shot))) => {
                            let badge = shot.context_badge();
                            let ax_preview = shot.accessible_text.as_deref().map(|t| {
                                let head: String = t.chars().take(480).collect();
                                format!("\n<window-text>\n{head}\n</window-text>")
                            });
                            if this.attached_images.len() < 6 {
                                this.attached_images.push(shot.image);
                            }
                            if badge.is_some() || ax_preview.is_some() {
                                let tag = badge.unwrap_or_else(|| "[Appshot]".into());
                                let suffix = ax_preview.unwrap_or_default();
                                let cur = this.input.read(cx).value().to_string();
                                if !cur.contains(&tag) {
                                    let next = if cur.trim().is_empty() {
                                        format!("{tag}{suffix} ")
                                    } else {
                                        format!("{tag}{suffix}\n{cur}")
                                    };
                                    this.input.update(cx, |s, cx| {
                                        s.set_value(next, window, cx);
                                        s.focus(window, cx);
                                    });
                                }
                            }
                            this.input.update(cx, |s, cx| s.focus(window, cx));
                            this.notice = match this.language {
                                Language::Chinese => {
                                    format!(
                                        "已附加窗口截图（共 {} 张）",
                                        this.attached_images.len()
                                    )
                                }
                                Language::English => {
                                    format!(
                                        "Window captured ({} attached)",
                                        this.attached_images.len()
                                    )
                                }
                            };
                        }
                        Ok(Ok(None)) => {
                            this.notice = match this.language {
                                Language::Chinese => {
                                    "已取消窗口抓图，可再次点击「窗口抓图」重试".into()
                                }
                                Language::English => {
                                    "Window capture cancelled; click Appshot to retry".into()
                                }
                            };
                        }
                        Ok(Err(err)) => {
                            this.notice = match this.language {
                                Language::Chinese => format!("窗口抓图失败：{err}（可点击重试）"),
                                Language::English => format!("Window capture failed: {err}"),
                            };
                        }
                        Err(err) => {
                            this.notice = match this.language {
                                Language::Chinese => format!("窗口抓图任务异常：{err}"),
                                Language::English => format!("Window capture error: {err}"),
                            };
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.input.read(cx).value().trim().to_string();
        if prompt.is_empty() && self.attached_images.is_empty() {
            return;
        }
        let skills = std::mem::take(&mut self.attached_skills);
        let files = std::mem::take(&mut self.attached_files);
        let images = std::mem::take(&mut self.attached_images);
        let app_weak = self.app.clone();
        let res = app_weak.update(cx, |app, cx| {
            app.submit_quick_ask_with_attachments(prompt.clone(), skills, files, images, cx);
        });
        match res {
            Ok(()) => {
                self._sub = None;
                self.input.update(cx, |s, cx| s.set_value("", window, cx));
                let wh = window.window_handle();
                crate::diagnostics::record_window_lifecycle_event(
                    "quick_ask_close",
                    Some(format!("{:?}", wh.window_id())),
                    "QuickAskView submit",
                );
                cx.defer(move |app| {
                    let _ = wh.update(app, |_, w, _| w.remove_window());
                });
            }
            Err(_) => {
                self.notice = match self.language {
                    Language::Chinese => "主窗口不可用".into(),
                    Language::English => "Main window unavailable".into(),
                };
                cx.notify();
            }
        }
    }
}

impl Render for QuickAskView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let is_zh = self.language == Language::Chinese;
        let send_label = if is_zh { "发送" } else { "Ask" };
        let _ = is_zh;
        let appshot_tip = if is_zh {
            "抓取应用窗口 (Appshot)"
        } else {
            "Capture Window (Appshot)"
        };

        let current_val = self.input.read(cx).value().to_string();
        let suggestions: Vec<(char, usize, String, String)> =
            if let Some((trig, start_idx, q)) = detect_quick_ask_trigger(&current_val) {
                if let Some(main_ent) = self.app.upgrade() {
                    let app_ref = main_ent.read(cx);
                    if trig == '@' {
                        app_ref
                            .ws_index
                            .workspace_files
                            .iter()
                            .filter(|f| q.is_empty() || f.to_lowercase().contains(&q))
                            .take(6)
                            .map(|f| ('@', start_idx, f.clone(), format!("@{f}")))
                            .collect()
                    } else {
                        app_ref
                            .skill_registry
                            .all()
                            .iter()
                            .filter(|s| {
                                q.is_empty()
                                    || s.id.to_lowercase().contains(&q)
                                    || s.name.to_lowercase().contains(&q)
                                    || s.name_en.to_lowercase().contains(&q)
                            })
                            .take(6)
                            .map(|s| {
                                (
                                    '$',
                                    start_idx,
                                    s.id.clone(),
                                    format!("${}", s.localized_name(is_zh)),
                                )
                            })
                            .collect()
                    }
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

        let has_chips = !self.attached_files.is_empty()
            || !self.attached_skills.is_empty()
            || !self.attached_images.is_empty();

        div()
            .v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .bg(rgb(colors.root_bg))
            .text_color(rgb(colors.text_primary))
            .when(!self.notice.is_empty(), |col| {
                col.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(px(11.))
                        .text_color(rgb(colors.link))
                        .child(Icon::new(Glyph::Sparkles).size(px(12.)))
                        .child(self.notice.clone()),
                )
            })
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.input)))
                    .child(
                        Button::new("quick-ask-appshot-btn")
                            .secondary()
                            .small()
                            .disabled(self.appshot_busy)
                            .tooltip(appshot_tip)
                            .child(if is_zh { "窗口抓图" } else { "Appshot" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.capture_appshot(window, cx);
                            })),
                    )
                    .child(
                        Button::new("quick-ask-submit-btn")
                            .primary()
                            .small()
                            .child(send_label)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit(window, cx);
                            })),
                    ),
            )
            .when(!suggestions.is_empty(), |col| {
                col.child(div().h_flex().flex_wrap().gap(px(4.)).children(
                    suggestions.into_iter().enumerate().map(
                        |(idx, (trig, start_idx, val_id, display_lbl))| {
                            Button::new(format!("qa-sug-{idx}"))
                                .secondary()
                                .xsmall()
                                .child(
                                    div()
                                        .max_w(px(210.))
                                        .truncate()
                                        .text_size(px(11.))
                                        .child(display_lbl),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_autocomplete_token(
                                        trig,
                                        start_idx,
                                        val_id.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                        },
                    ),
                ))
            })
            .when(has_chips, |col| {
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(self.attached_files.iter().cloned().enumerate().map(
                            |(idx, f)| {
                                let rm = f.clone();
                                Button::new(format!("qa-chip-f-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(format!("@{f} ×"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.attached_files.retain(|x| x != &rm);
                                        cx.notify();
                                    }))
                            },
                        ))
                        .children(self.attached_skills.iter().cloned().enumerate().map(
                            |(idx, s)| {
                                let rm = s.clone();
                                Button::new(format!("qa-chip-s-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(format!("${s} ×"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.attached_skills.retain(|x| x != &rm);
                                        cx.notify();
                                    }))
                            },
                        ))
                        .when(!self.attached_images.is_empty(), |row| {
                            let img_count = self.attached_images.len();
                            row.child(
                                Button::new("qa-chip-imgs")
                                    .ghost()
                                    .xsmall()
                                    .child(if is_zh {
                                        format!("Appshot ×{img_count} (点击移除)")
                                    } else {
                                        format!("Appshot ×{img_count} ×")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.attached_images.clear();
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
    }
}

pub fn open_quick_ask_window(
    app: WeakEntity<crate::PiDesktopApp>,
    language: Language,
    cx: &mut App,
) {
    let win_title = match language {
        Language::Chinese => "Quick Ask 快速伴随窗",
        Language::English => "Quick Ask Companion",
    };
    let options = popout_window_options(win_title, size(px(620.), px(164.)), cx);
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| QuickAskView::new(app, language, window, cx))
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{
        build_popout_diff_rows, build_popout_file_rows, detect_quick_ask_trigger, DetachedDockKind,
    };

    #[test]
    fn detached_dock_kind_variants_are_distinct() {
        assert_ne!(DetachedDockKind::SidePane, DetachedDockKind::Terminal);
    }

    #[test]
    fn detect_quick_ask_trigger_handles_cjk_fullwidth_whitespace() {
        // CJK full-width space U+3000 is 3 bytes in UTF-8.
        let with_fullwidth = "你好\u{3000}@main.rs";
        let hit = detect_quick_ask_trigger(with_fullwidth);
        assert_eq!(
            hit,
            Some(('@', "你好\u{3000}".len(), "main.rs".to_string()))
        );
        assert_eq!(detect_quick_ask_trigger("测试\u{3000}普通文本"), None);
    }

    #[test]
    fn popout_file_and_diff_row_builders_highlight_cleanly() {
        let file_rows = build_popout_file_rows(
            "src/main.rs",
            &[
                "fn main() {".to_string(),
                "    println!(\"hi\");".to_string(),
            ],
            true,
        );
        assert_eq!(file_rows.len(), 2);
        assert_eq!(file_rows[0].0, 1);

        let diff_rows = build_popout_diff_rows(
            "src/main.rs",
            "@@ -1,1 +1,2 @@\n fn main() {}\n+let x = 42;\n",
            false,
        );
        assert_eq!(diff_rows.len(), 3);
    }
}
