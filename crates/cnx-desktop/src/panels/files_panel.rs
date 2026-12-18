use super::*;

impl PiDesktopApp {
    fn cached_file_tree_rows(
        &self,
        ws: &PathBuf,
        cx: &mut Context<Self>,
    ) -> std::sync::Arc<Vec<crate::file_browser::FileTreeRow>> {
        use std::hash::{Hash, Hasher};
        let show_dotfiles = self.ws_ops.file_tree_show_dotfiles;
        let filter_query = self
            .ws_ops
            .file_tree_filter_input
            .read(cx)
            .value()
            .to_string();
        let mut base_h = std::collections::hash_map::DefaultHasher::new();
        show_dotfiles.hash(&mut base_h);
        filter_query.hash(&mut base_h);
        self.review.files.len().hash(&mut base_h);
        for gf in &self.review.files {
            gf.hash(&mut base_h);
        }
        let mut expanded_sig = base_h.finish();
        for dir in &self.ws_ops.file_tree_expanded {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            dir.hash(&mut h);
            expanded_sig =
                expanded_sig.wrapping_add(h.finish().rotate_left(11) ^ 0x9e37_79b9_7f4a_7c15);
        }
        let now = std::time::Instant::now();
        let mut cache = self.caches.file_tree_cache.borrow_mut();
        let fresh = cache.as_ref().is_some_and(|c| {
            c.workspace == *ws
                && c.expanded_sig == expanded_sig
                && now.duration_since(c.refreshed_at) < std::time::Duration::from_secs(5)
        });
        if fresh {
            return cache.as_ref().unwrap().rows.clone();
        }
        let placeholder = cache
            .as_ref()
            .filter(|c| c.workspace == *ws)
            .map(|c| c.rows.clone())
            .unwrap_or_else(|| std::sync::Arc::new(Vec::new()));
        *cache = Some(CachedFileTree {
            workspace: ws.clone(),
            expanded_sig,
            refreshed_at: now,
            rows: placeholder.clone(),
        });
        drop(cache);
        let ws_bg = ws.clone();
        let ws_done = ws.clone();
        let expanded_bg = self.ws_ops.file_tree_expanded.clone();
        cx.spawn(async move |this, cx| {
            let built = cx
                .background_executor()
                .spawn(async move {
                    let git_map = crate::file_browser::collect_workspace_git_status_map(&ws_bg);
                    std::sync::Arc::new(crate::file_browser::build_visible_file_tree_with_git(
                        &ws_bg,
                        &expanded_bg,
                        show_dotfiles,
                        &filter_query,
                        &git_map,
                        200,
                    ))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let changed = {
                    let c = this.caches.file_tree_cache.borrow();
                    c.as_ref()
                        .is_none_or(|prev| prev.workspace != ws_done || *prev.rows != *built)
                };
                *this.caches.file_tree_cache.borrow_mut() = Some(CachedFileTree {
                    workspace: ws_done,
                    expanded_sig,
                    refreshed_at: std::time::Instant::now(),
                    rows: built,
                });
                if changed {
                    this.notify_review(cx);
                }
            });
        })
        .detach();
        placeholder
    }

    pub(super) fn files_browser_panel(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_remote =
            self.remote_sandbox_plugin_enabled() && self.session.remote_sandbox_id.is_some();
        let ws = self.active_workspace_dir();
        let rows = if is_remote {
            std::sync::Arc::new(Vec::new())
        } else {
            self.cached_file_tree_rows(&ws, cx)
        };
        let dark = Theme::global(cx).is_dark();

        let tree_col = self.files_browser_tree_col(is_remote, &rows, colors, cx);
        let preview_col = self.files_browser_preview_col(is_remote, dark, colors, cx);
        let env_drawer = self.files_env_drawer(colors, cx);
        let stats_drawer = self.files_stats_drawer(colors, cx);
        let deps_drawer = self.files_deps_drawer(colors, cx);
        let caches_drawer = self.files_caches_drawer(colors, cx);

        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .pt_2()
                    .gap_2()
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .font_medium()
                            .text_color(rgba(colors.foreground_subtle))
                            .child(self.tr("工作区文件", "Workspace files")),
                    )
                    .child(
                        Button::new("files-open-search-btn")
                            .ghost()
                            .xsmall()
                            .child(self.tr("全文搜索", "Search in files"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlay_ui.right_panel_tab = RightPanelTab::Search;
                                this.notify_review(cx);
                            })),
                    ),
            )
            .when_some(env_drawer, |col, drawer| {
                col.child(div().px_2().pt_2().child(drawer))
            })
            .when_some(stats_drawer, |col, drawer| {
                col.child(div().px_2().pt_1().child(drawer))
            })
            .when_some(deps_drawer, |col, drawer| {
                col.child(div().px_2().pt_1().child(drawer))
            })
            .when_some(caches_drawer, |col, drawer| {
                col.child(div().px_2().pt_1().child(drawer))
            })
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(tree_col)
                    .child(preview_col),
            )
            .into_any_element()
    }
}
