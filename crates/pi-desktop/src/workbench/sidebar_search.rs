use super::*;

impl PiDesktopApp {
    pub(crate) fn workspace_name(&self) -> String {
        self.workspace_dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.workspace_dir.display().to_string())
    }
    pub(super) fn search_modal(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self
            .sidebar
            .search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let has_query = !query.is_empty();

        let fulltext_hits: Arc<Vec<pi_agent_core::TranscriptSearchHit>> = if has_query {
            let mut memory_sig = crate::ui_primitives::session_change_sig(&self.session);
            for s in self.session_history.values() {
                if s.id != self.session.id && !s.messages.is_empty() {
                    let sig = crate::ui_primitives::session_change_sig(s);
                    memory_sig =
                        memory_sig.wrapping_add(sig.rotate_left(13) ^ 0x9e37_79b9_7f4a_7c15);
                }
            }
            let mut fts_ver = self.caches.search_fts_ver.get();
            let fts_pending_or_stale = self.persistence.fts_index.is_some()
                && self
                    .caches
                    .search_fts_cache
                    .borrow()
                    .as_ref()
                    .is_none_or(|(cq, _)| cq != &query);
            let cached_merged = if !fts_pending_or_stale {
                let guard = self.caches.search_merged_cache.borrow();
                guard
                    .as_ref()
                    .filter(|(cq, cm, cf, _)| cq == &query && *cm == memory_sig && *cf == fts_ver)
                    .map(|(_, _, _, hits)| Arc::clone(hits))
            } else {
                None
            };
            if let Some(hits) = cached_merged {
                hits
            } else {
                let cached_mem = {
                    let cache = self.caches.search_memory_cache.borrow();
                    cache
                        .as_ref()
                        .filter(|(cq, csig, _)| cq == &query && *csig == memory_sig)
                        .map(|(_, _, hits)| hits.clone())
                };
                let memory_hits = if let Some(hits) = cached_mem {
                    hits
                } else {
                    let mut refs: Vec<&pi_agent_core::Session> = Vec::new();
                    refs.push(&self.session);
                    for s in self.session_history.values() {
                        if s.id != self.session.id && !s.messages.is_empty() {
                            refs.push(s);
                        }
                    }
                    let hits = pi_agent_core::transcript_search::search_sessions_fulltext(
                        &refs, &query, 24,
                    );
                    *self.caches.search_memory_cache.borrow_mut() =
                        Some((query.clone(), memory_sig, hits.clone()));
                    hits
                };
                let fts_hits = if let Some(fts) = self.persistence.fts_index.clone() {
                    let mut cache = self.caches.search_fts_cache.borrow_mut();
                    if let Some((cached_q, hits)) = cache.as_ref() {
                        if cached_q == &query {
                            hits.clone()
                        } else {
                            let prev = hits.clone();
                            *cache = Some((query.clone(), prev.clone()));
                            drop(cache);
                            let q_bg = query.clone();
                            cx.spawn(async move |this, cx| {
                                let hits = cx
                                    .background_executor()
                                    .spawn(async move {
                                        let rows = fts.search(&q_bg, 24);
                                        (q_bg, rows)
                                    })
                                    .await;
                                let _ = this.update(cx, |this, cx| {
                                    let (done_q, rows) = hits;
                                    let changed = {
                                        let cache = this.caches.search_fts_cache.borrow();
                                        cache.as_ref().is_none_or(|(cq, _)| cq == &done_q)
                                    };
                                    if changed {
                                        *this.caches.search_fts_cache.borrow_mut() =
                                            Some((done_q, rows));
                                        this.caches
                                            .search_fts_ver
                                            .set(this.caches.search_fts_ver.get().wrapping_add(1));
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                            prev
                        }
                    } else {
                        *cache = Some((query.clone(), Vec::new()));
                        drop(cache);
                        let q_bg = query.clone();
                        cx.spawn(async move |this, cx| {
                            let hits = cx
                                .background_executor()
                                .spawn(async move {
                                    let rows = fts.search(&q_bg, 24);
                                    (q_bg, rows)
                                })
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                let (done_q, rows) = hits;
                                let changed = {
                                    let cache = this.caches.search_fts_cache.borrow();
                                    cache.as_ref().is_none_or(|(cq, _)| cq == &done_q)
                                };
                                if changed {
                                    *this.caches.search_fts_cache.borrow_mut() =
                                        Some((done_q, rows));
                                    this.caches
                                        .search_fts_ver
                                        .set(this.caches.search_fts_ver.get().wrapping_add(1));
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                fts_ver = self.caches.search_fts_ver.get();
                let mut merged = Vec::with_capacity(24);
                let mut seen = std::collections::HashSet::new();
                for hit in memory_hits.into_iter().chain(fts_hits) {
                    if seen.insert((hit.session_id.clone(), hit.message_id.clone())) {
                        merged.push(hit);
                    }
                }
                merged.sort_by_key(|h| std::cmp::Reverse(h.updated_at));
                merged.truncate(24);
                let arc = Arc::new(merged);
                *self.caches.search_merged_cache.borrow_mut() =
                    Some((query.clone(), memory_sig, fts_ver, Arc::clone(&arc)));
                arc
            }
        } else {
            Arc::new(Vec::new())
        };

        let matching_conversations: Vec<_> = self
            .conversations
            .iter()
            .filter(|entry| {
                let has_history = if entry.id == self.session.id {
                    !self.session.messages.is_empty()
                } else if let Some(s) = self.session_history.get(&entry.id) {
                    !s.messages.is_empty()
                } else {
                    self.session_summaries
                        .get(&entry.id)
                        .is_some_and(|sum| sum.message_count > 0)
                };
                has_history && (!has_query || contains_ignore_case(&entry.title, &query))
            })
            .collect();

        div()
            .id("search-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000055))
            .h_flex()
            .justify_center()
            .items_start()
            .pt(px(90.))
            .on_click(cx.listener(|this, _, window, cx| {
                this.sidebar.search_open = false;
                this.focus_composer(window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .id("search-modal-card")
                    .w(px(640.))
                    .max_w(px(640.))
                    .bg(rgb(c.card_bg))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .rounded(px(16.))
                    .shadow_xl()
                    .overflow_hidden()
                    .v_flex()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .h(px(52.))
                            .px_4()
                            .h_flex()
                            .items_center()
                            .gap_3()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .child(
                                Icon::new(Glyph::Search)
                                    .size(px(18.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.sidebar.search_input)),
                            )
                            .child(
                                Button::new("close-search-modal-esc")
                                    .ghost()
                                    .small()
                                    .h(px(24.))
                                    .px(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_medium()
                                            .text_color(rgba(c.foreground_subtle))
                                            .child("Esc"),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.sidebar.search_open = false;
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px_4()
                            .pt_3()
                            .pb_1()
                            .text_size(px(12.))
                            .font_medium()
                            .text_color(rgba(c.foreground_subtlest))
                            .child(if has_query {
                                self.tr("搜索结果", "Search Results")
                            } else {
                                self.tr("最近任务", "Recent Tasks")
                            }),
                    )
                    .child(
                        div()
                            .id("search-modal-results")
                            .px_2()
                            .pb_2()
                            .max_h(px(360.))
                            .overflow_y_scroll()
                            .v_flex()
                            .gap(px(2.))
                            .when(
                                matching_conversations.is_empty() && fulltext_hits.is_empty(),
                                |list| {
                                    list.child(
                                        div()
                                            .h_flex()
                                            .v_flex()
                                            .items_center()
                                            .justify_center()
                                            .py_8()
                                            .gap_2()
                                            .child(
                                                Icon::new(Glyph::Search)
                                                    .size(px(24.))
                                                    .text_color(rgba(c.foreground_subtlest)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .text_color(rgba(c.foreground_subtlest))
                                                    .child(if has_query {
                                                        self.tr("暂无搜索结果", "No results found")
                                                    } else {
                                                        self.tr("暂无任务", "No tasks")
                                                    }),
                                            ),
                                    )
                                },
                            )
                            .children(matching_conversations.into_iter().map(|entry| {
                                let id = entry.id.clone();
                                let is_active = entry.is_active;
                                Button::new(format!("search-modal-item-{}", entry.id))
                                    .ghost()
                                    .small()
                                    .h(px(38.))
                                    .rounded(px(8.))
                                    .justify_start()
                                    .px_3()
                                    .w_full()
                                    .selected(is_active)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_conversation(&id, window, cx);
                                        this.sidebar.search_open = false;
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(13.))
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(entry.title.clone()),
                                            )
                                            .when(is_active, |row| {
                                                row.child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgba(c.selected))
                                                        .text_size(px(11.))
                                                        .font_medium()
                                                        .text_color(rgb(c.link))
                                                        .child(self.tr("当前任务", "Current")),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(rgba(c.foreground_subtlest))
                                                    .child(self.workspace_name()),
                                            ),
                                    )
                            }))
                            .when(!fulltext_hits.is_empty(), |list| {
                                list.child(
                                    div()
                                        .px_3()
                                        .pt_2()
                                        .pb_1()
                                        .text_size(px(11.))
                                        .font_medium()
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("全文对话命中", "Full-Text Content Matches"),
                                            fulltext_hits.len()
                                        )),
                                )
                                .children(
                                    fulltext_hits.iter().enumerate().map(|(idx, hit)| {
                                        let sid = hit.session_id.clone();
                                        Button::new(format!("search-ft-item-{idx}"))
                                            .ghost()
                                            .small()
                                            .h(px(48.))
                                            .rounded(px(8.))
                                            .justify_start()
                                            .px_3()
                                            .w_full()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.activate_conversation(&sid, window, cx);
                                                this.sidebar.search_open = false;
                                                this.focus_composer(window, cx);
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .v_flex()
                                                    .gap(px(1.))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .font_medium()
                                                            .text_color(rgb(c.text_primary))
                                                            .truncate()
                                                            .child(format!(
                                                                "{} · [{}]",
                                                                hit.session_title, hit.role
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .truncate()
                                                            .child(hit.snippet.clone()),
                                                    ),
                                            )
                                    }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_4()
                            .px_4()
                            .py_2()
                            .border_t_1()
                            .border_color(rgba(c.card_border))
                            .text_size(px(11.))
                            .text_color(rgba(c.foreground_subtlest))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .child("↑"),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .child("↓"),
                                    )
                                    .child(self.tr("选择", "Select")),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .child("↵"),
                                    )
                                    .child(self.tr("打开", "Open")),
                            ),
                    ),
            )
            .into_any_element()
    }
}
