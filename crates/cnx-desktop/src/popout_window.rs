use crate::i18n::Language;
use crate::review::{self, ReviewMode};
use crate::syntax::highlight_code_line_ranges;
use crate::theme::ThemeColors;
use cnx_runtime::{Message, Role};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, Theme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;
use std::time::Duration;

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
        last_msg_len: usize,
        raw_msg_count: usize,
        session_id: Option<String>,
        app: Option<WeakEntity<crate::PiDesktopApp>>,
        is_running: bool,
        _poll_task: Option<Task<()>>,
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

pub struct PopoutWindowView {
    kind: PopoutKind,
    language: Language,
    scroll: ScrollHandle,
    thread_list: gpui::ListState,
    thread_item_count: usize,
    diff_list: gpui::ListState,
    diff_cache: std::cell::RefCell<Option<CachedPopoutDiff>>,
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
        };
        view.refresh_diff(cx);
        view
    }

    pub fn new_thread(title: String, messages: Vec<Message>, language: Language) -> Self {
        let raw_msg_count = messages.len();
        let last_msg_len = messages.last().map_or(0, |m| m.content.len());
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
                last_msg_len,
                raw_msg_count,
                session_id: None,
                app: None,
                is_running: false,
                _poll_task: None,
            },
            language,
            scroll: ScrollHandle::new(),
            thread_list: gpui::ListState::new(count, gpui::ListAlignment::Bottom, px(240.)),
            thread_item_count: count,
            diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            diff_cache: std::cell::RefCell::new(None),
        }
    }

    pub fn new_thread_live(
        app: WeakEntity<crate::PiDesktopApp>,
        session_id: String,
        title: String,
        messages: Vec<Message>,
        is_running: bool,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Self {
        let app_poll = app.clone();
        let sid_poll = session_id.clone();
        enum PollTick {
            Closed,
            Unchanged,
            Snapshot(Option<(String, Vec<Message>, bool)>),
        }
        let mut last_sig: Option<u64> = None;
        let mut idle_ticks: u32 = 0;
        let mut was_running = true;
        let task = cx.spawn(async move |this, cx| loop {
            let poll_ms = if was_running {
                400
            } else if idle_ticks >= 6 {
                2000
            } else {
                600
            };
            cx.background_executor()
                .timer(Duration::from_millis(poll_ms))
                .await;
            let tick = cx.update(|app_cx| {
                let Some(ent) = app_poll.upgrade() else {
                    return PollTick::Closed;
                };
                let app_ref = ent.read(app_cx);
                let sig = app_ref.live_thread_signature(&sid_poll);
                if sig.is_some() && sig == last_sig {
                    return PollTick::Unchanged;
                }
                last_sig = sig;
                PollTick::Snapshot(app_ref.live_thread_snapshot(&sid_poll))
            });
            match tick {
                PollTick::Closed => break,
                PollTick::Unchanged => {
                    idle_ticks = idle_ticks.saturating_add(1);
                    if this.upgrade().is_none() {
                        break;
                    }
                }
                PollTick::Snapshot(snap) => {
                    idle_ticks = 0;
                    if let Some((_, _, next_running)) = snap.as_ref() {
                        was_running = *next_running;
                    }
                    let keep = this
                        .update(cx, |this, cx| {
                            if let PopoutKind::Thread {
                                title,
                                visible_messages,
                                last_msg_len,
                                raw_msg_count,
                                is_running,
                                ..
                            } = &mut this.kind
                            {
                                if let Some((next_title, next_msgs, next_running)) = snap {
                                    let next_raw_count = next_msgs.len();
                                    let next_last_len =
                                        next_msgs.last().map_or(0, |m| m.content.len());
                                    if *title != next_title
                                        || *raw_msg_count != next_raw_count
                                        || *last_msg_len != next_last_len
                                        || *is_running != next_running
                                    {
                                        *title = next_title;
                                        *visible_messages = std::sync::Arc::new(
                                            next_msgs
                                                .into_iter()
                                                .filter(|m| m.role != Role::System)
                                                .collect(),
                                        );
                                        *raw_msg_count = next_raw_count;
                                        *last_msg_len = next_last_len;
                                        *is_running = next_running;
                                        cx.notify();
                                    }
                                }
                            }
                        })
                        .is_ok();
                    if !keep {
                        break;
                    }
                }
            }
        });
        let raw_msg_count = messages.len();
        let last_msg_len = messages.last().map_or(0, |m| m.content.len());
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
                last_msg_len,
                raw_msg_count,
                session_id: Some(session_id),
                app: Some(app),
                is_running,
                _poll_task: Some(task),
            },
            language,
            scroll: ScrollHandle::new(),
            thread_list: gpui::ListState::new(initial_count, gpui::ListAlignment::Bottom, px(240.)),
            thread_item_count: initial_count,
            diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
            diff_cache: std::cell::RefCell::new(None),
        }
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
                                    .min_w_0()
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
                                    .child(format!("Diff — {}", workspace.display())),
                            )
                            .child(div().flex_1())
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
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(960.), px(680.)),
            cx,
        ))),
        focus: true,
        show: true,
        is_resizable: true,
        ..Default::default()
    };
    cx.open_window(options, move |_, cx| {
        cx.new(|cx| PopoutWindowView::new_diff(workspace, language, cx))
    })
    .detach();
}

pub fn open_popout_thread(title: String, messages: Vec<Message>, language: Language, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(760.), px(640.)),
            cx,
        ))),
        focus: true,
        show: true,
        is_resizable: true,
        ..Default::default()
    };
    cx.open_window(options, move |_, cx| {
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
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(760.), px(640.)),
            cx,
        ))),
        focus: true,
        show: true,
        is_resizable: true,
        ..Default::default()
    };
    cx.open_window(options, move |_, cx| {
        cx.new(|cx| {
            PopoutWindowView::new_thread_live(
                app, session_id, title, messages, is_running, language, cx,
            )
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
    _sub: Subscription,
}

fn detect_quick_ask_trigger(val: &str) -> Option<(char, usize, String)> {
    let last_ws = val
        .rfind(char::is_whitespace)
        .map(|idx| idx + 1)
        .unwrap_or(0);
    let tok = &val[last_ws..];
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
            _sub: sub,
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
        let prefix = if token_start <= current.len() {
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
            Language::Chinese => "请点击目标应用窗口...".into(),
            Language::English => "Click target window...".into(),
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
                            if this.attached_images.len() < 6 {
                                this.attached_images.push(shot.image);
                            }
                            if let Some(tag) = badge {
                                let cur = this.input.read(cx).value().to_string();
                                if !cur.contains(&tag) {
                                    let next = if cur.trim().is_empty() {
                                        format!("{tag} ")
                                    } else {
                                        format!("{tag} {cur}")
                                    };
                                    this.input.update(cx, |s, cx| {
                                        s.set_value(next, window, cx);
                                        s.focus(window, cx);
                                    });
                                }
                            }
                            this.notice.clear();
                        }
                        Ok(Ok(None)) => {
                            this.notice.clear();
                        }
                        Ok(Err(err)) => {
                            this.notice = err.to_string();
                        }
                        Err(err) => {
                            this.notice = err.to_string();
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
                self.input.update(cx, |s, cx| s.set_value("", window, cx));
                window.remove_window();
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
        let title_label = if is_zh {
            "Quick Ask 快速伴随窗 (⌥Space)"
        } else {
            "Quick Ask Companion (⌥Space)"
        };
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
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(Glyph::Sparkles).size(px(14.)))
                            .child(div().text_size(px(12.)).font_semibold().child(title_label)),
                    )
                    .when(!self.notice.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(colors.link))
                                .child(self.notice.clone()),
                        )
                    }),
            )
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
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(620.), px(164.)),
            cx,
        ))),
        focus: true,
        show: true,
        is_resizable: true,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| QuickAskView::new(app, language, window, cx))
    })
    .detach();
}
