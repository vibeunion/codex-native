//! Recursive binary split tree (`TerminalSplitNode`) for terminal workspace tabs,
//! supporting nested horizontal (`⌘D`, left/right) and vertical (`⇧⌘D`, top/bottom) splits,
//! per-pane GPUI `FocusHandle` and `UniformListScrollHandle`, pixel-measured `(rows, cols)`
//! `TIOCSWINSZ` resize deduplication, and `4px` draggable split ratios.

use gpui_kit::gpui::{px, FocusHandle, Pixels, UniformListScrollHandle};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

pub const DEFAULT_TERMINAL_HEIGHT_PX: u16 = 240;

pub fn effective_terminal_drawer_height(viewport_height: Pixels, pref_px: u16) -> Pixels {
    let max_px = (f32::from(viewport_height) * 0.65).max(160.0);
    px(f32::from(pref_px).clamp(160.0, max_px))
}

/// Direction along which two child terminal panes are arranged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    /// Side-by-side (`h_flex`: `first` on left, `second` on right).
    Horizontal,
    /// Stacked (`v_flex`: `first` on top, `second` on bottom).
    Vertical,
}

/// Per-pane GPUI interactive runtime state (scroll handle, keyboard focus, and resize watermark).
#[derive(Clone)]
pub struct TerminalPaneRuntime {
    pub pane_id: String,
    pub pty_tab_id: String,
    pub focus: Option<FocusHandle>,
    pub scroll: UniformListScrollHandle,
    pub last_ver: Rc<Cell<(u64, u64)>>,
    pub last_dims: Rc<Cell<(u16, u16)>>,
}

impl TerminalPaneRuntime {
    pub fn new(pane_id: String, pty_tab_id: String, focus: FocusHandle) -> Self {
        Self::with_optional_focus(pane_id, pty_tab_id, Some(focus))
    }

    pub fn with_optional_focus(
        pane_id: String,
        pty_tab_id: String,
        focus: Option<FocusHandle>,
    ) -> Self {
        Self {
            pane_id,
            pty_tab_id,
            focus,
            scroll: UniformListScrollHandle::new(),
            last_ver: Rc::new(Cell::new((0, 0))),
            last_dims: Rc::new(Cell::new((0, 0))),
        }
    }

    pub fn new_headless(pane_id: String, pty_tab_id: String) -> Self {
        Self::with_optional_focus(pane_id, pty_tab_id, None)
    }
}

/// Recursive pure-GPUI binary split tree for terminal panes inside a terminal workspace tab.
#[derive(Clone)]
pub enum TerminalSplitNode {
    Pane(TerminalPaneRuntime),
    Split {
        split_id: String,
        axis: SplitAxis,
        ratio: f32,
        first: Box<TerminalSplitNode>,
        second: Box<TerminalSplitNode>,
        /// Live pixel span (width for `Horizontal`, height for `Vertical`) recorded during GPUI paint.
        container_span_px: Rc<Cell<f32>>,
    },
}

pub const MIN_SPLIT_RATIO: f32 = 0.18;
pub const MAX_SPLIT_RATIO: f32 = 0.82;

impl TerminalSplitNode {
    pub fn single(pane: TerminalPaneRuntime) -> Self {
        Self::Pane(pane)
    }

    pub fn pane_count(&self) -> usize {
        match self {
            Self::Pane(_) => 1,
            Self::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }

    pub fn first_pane(&self) -> &TerminalPaneRuntime {
        match self {
            Self::Pane(pane) => pane,
            Self::Split { first, .. } => first.first_pane(),
        }
    }

    pub fn find_pane(&self, target_pane_id: &str) -> Option<&TerminalPaneRuntime> {
        match self {
            Self::Pane(pane) => (pane.pane_id == target_pane_id).then_some(pane),
            Self::Split { first, second, .. } => first
                .find_pane(target_pane_id)
                .or_else(|| second.find_pane(target_pane_id)),
        }
    }

    pub fn find_pane_by_tab(&self, pty_tab_id: &str) -> Option<&TerminalPaneRuntime> {
        match self {
            Self::Pane(pane) => (pane.pty_tab_id == pty_tab_id).then_some(pane),
            Self::Split { first, second, .. } => first
                .find_pane_by_tab(pty_tab_id)
                .or_else(|| second.find_pane_by_tab(pty_tab_id)),
        }
    }

    pub fn contains_pty_tab(&self, pty_tab_id: &str) -> bool {
        self.find_pane_by_tab(pty_tab_id).is_some()
    }

    pub fn collect_panes<'a>(&'a self, out: &mut Vec<&'a TerminalPaneRuntime>) {
        match self {
            Self::Pane(pane) => out.push(pane),
            Self::Split { first, second, .. } => {
                first.collect_panes(out);
                second.collect_panes(out);
            }
        }
    }

    pub fn collect_pty_tab_ids(&self, out: &mut Vec<String>) {
        match self {
            Self::Pane(pane) => out.push(pane.pty_tab_id.clone()),
            Self::Split { first, second, .. } => {
                first.collect_pty_tab_ids(out);
                second.collect_pty_tab_ids(out);
            }
        }
    }

    /// Splits `target_pane_id` along `axis`, keeping the existing pane as `first` and placing
    /// `new_pane` as `second` with an initial 50/50 ratio.
    pub fn split_pane(
        &mut self,
        target_pane_id: &str,
        split_id: String,
        axis: SplitAxis,
        new_pane: TerminalPaneRuntime,
    ) -> bool {
        match self {
            Self::Pane(existing) => {
                if existing.pane_id != target_pane_id {
                    return false;
                }
                let first_node = Box::new(Self::Pane(existing.clone()));
                let second_node = Box::new(Self::Pane(new_pane));
                *self = Self::Split {
                    split_id,
                    axis,
                    ratio: 0.5,
                    first: first_node,
                    second: second_node,
                    container_span_px: Rc::new(Cell::new(600.0)),
                };
                true
            }
            Self::Split { first, second, .. } => {
                if first.split_pane(target_pane_id, split_id.clone(), axis, new_pane.clone()) {
                    true
                } else {
                    second.split_pane(target_pane_id, split_id, axis, new_pane)
                }
            }
        }
    }

    /// Removes `target_pane_id` from the tree, collapsing its parent `Split` into the surviving sibling.
    /// Returns `None` if the root itself was the closed single pane.
    pub fn close_pane(self, target_pane_id: &str) -> Option<Self> {
        match self {
            Self::Pane(pane) => (pane.pane_id != target_pane_id).then_some(Self::Pane(pane)),
            Self::Split {
                split_id,
                axis,
                ratio,
                first,
                second,
                container_span_px,
            } => {
                let next_first = first.close_pane(target_pane_id);
                let next_second = second.close_pane(target_pane_id);
                match (next_first, next_second) {
                    (Some(f), Some(s)) => Some(Self::Split {
                        split_id,
                        axis,
                        ratio,
                        first: Box::new(f),
                        second: Box::new(s),
                        container_span_px,
                    }),
                    (Some(surviving), None) | (None, Some(surviving)) => Some(surviving),
                    (None, None) => None,
                }
            }
        }
    }

    /// Prunes any pane whose `pty_tab_id` is no longer present in `alive_tab_ids`.
    pub fn prune_missing_tabs(self, alive_tab_ids: &HashSet<&str>) -> Option<Self> {
        match self {
            Self::Pane(pane) => alive_tab_ids
                .contains(pane.pty_tab_id.as_str())
                .then_some(Self::Pane(pane)),
            Self::Split {
                split_id,
                axis,
                ratio,
                first,
                second,
                container_span_px,
            } => {
                let next_first = first.prune_missing_tabs(alive_tab_ids);
                let next_second = second.prune_missing_tabs(alive_tab_ids);
                match (next_first, next_second) {
                    (Some(f), Some(s)) => Some(Self::Split {
                        split_id,
                        axis,
                        ratio,
                        first: Box::new(f),
                        second: Box::new(s),
                        container_span_px,
                    }),
                    (Some(surviving), None) | (None, Some(surviving)) => Some(surviving),
                    (None, None) => None,
                }
            }
        }
    }

    /// Updates `ratio` (clamped to `MIN_SPLIT_RATIO..=MAX_SPLIT_RATIO`) on `target_split_id`.
    pub fn set_split_ratio(&mut self, target_split_id: &str, next_ratio: f32) -> bool {
        match self {
            Self::Pane(_) => false,
            Self::Split {
                split_id,
                ratio,
                first,
                second,
                ..
            } => {
                if split_id == target_split_id {
                    *ratio = next_ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                    true
                } else {
                    first.set_split_ratio(target_split_id, next_ratio)
                        || second.set_split_ratio(target_split_id, next_ratio)
                }
            }
        }
    }

    /// Cycles focus forward (`delta = 1`) or backward (`delta = -1`) among leaf panes.
    pub fn cycle_pane_id(&self, current_pane_id: &str, delta: isize) -> String {
        let mut panes = Vec::new();
        self.collect_panes(&mut panes);
        if panes.is_empty() {
            return current_pane_id.to_string();
        }
        let cur_idx = panes
            .iter()
            .position(|p| p.pane_id == current_pane_id)
            .unwrap_or(0);
        let len = panes.len() as isize;
        let next_idx = ((cur_idx as isize + delta).rem_euclid(len)) as usize;
        panes[next_idx].pane_id.clone()
    }
}

#[derive(Clone)]
pub struct TerminalWorkspaceTab {
    pub group_id: String,
    pub root: TerminalSplitNode,
    pub focused_pane_id: String,
}

impl TerminalWorkspaceTab {
    pub fn new_single(group_id: String, pane: TerminalPaneRuntime) -> Self {
        let focused_pane_id = pane.pane_id.clone();
        Self {
            group_id,
            root: TerminalSplitNode::single(pane),
            focused_pane_id,
        }
    }

    pub fn ensure_valid_focus(&mut self) {
        if self.root.find_pane(&self.focused_pane_id).is_none() {
            self.focused_pane_id = self.root.first_pane().pane_id.clone();
        }
    }

    pub fn focused_pane(&self) -> &TerminalPaneRuntime {
        self.root
            .find_pane(&self.focused_pane_id)
            .unwrap_or_else(|| self.root.first_pane())
    }

    pub fn to_persisted(
        &self,
        lookup_cwd: &dyn Fn(&str) -> Option<String>,
    ) -> cnx_app::desktop_state::PersistedTerminalWorkspaceLayout {
        let mut panes = Vec::new();
        self.root.collect_panes(&mut panes);
        let focused_leaf_index = panes
            .iter()
            .position(|p| p.pane_id == self.focused_pane_id)
            .unwrap_or(0);
        cnx_app::desktop_state::PersistedTerminalWorkspaceLayout {
            root: self.root.to_persisted(0, lookup_cwd),
            focused_leaf_index,
        }
    }
}

pub const MAX_PERSISTED_SPLIT_DEPTH: usize = 6;

impl TerminalSplitNode {
    pub fn to_persisted(
        &self,
        depth: usize,
        lookup_cwd: &dyn Fn(&str) -> Option<String>,
    ) -> cnx_app::desktop_state::PersistedTerminalSplitLayout {
        use cnx_app::desktop_state::{PersistedSplitAxis, PersistedTerminalSplitLayout};
        match self {
            Self::Pane(pane) => PersistedTerminalSplitLayout::Pane {
                cwd: lookup_cwd(&pane.pty_tab_id),
            },
            Self::Split {
                axis,
                ratio,
                first,
                second,
                ..
            } => {
                if depth >= MAX_PERSISTED_SPLIT_DEPTH {
                    return PersistedTerminalSplitLayout::Pane {
                        cwd: lookup_cwd(&first.first_pane().pty_tab_id),
                    };
                }
                let persisted_axis = match axis {
                    SplitAxis::Horizontal => PersistedSplitAxis::Horizontal,
                    SplitAxis::Vertical => PersistedSplitAxis::Vertical,
                };
                PersistedTerminalSplitLayout::Split {
                    axis: persisted_axis,
                    ratio: ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO),
                    first: Box::new(first.to_persisted(depth + 1, lookup_cwd)),
                    second: Box::new(second.to_persisted(depth + 1, lookup_cwd)),
                }
            }
        }
    }

    pub fn from_persisted(
        layout: &cnx_app::desktop_state::PersistedTerminalSplitLayout,
        depth: usize,
        next_seq: &mut usize,
        spawn_pane: &mut dyn FnMut(Option<&str>, usize) -> Option<TerminalPaneRuntime>,
    ) -> Option<Self> {
        use cnx_app::desktop_state::{PersistedSplitAxis, PersistedTerminalSplitLayout};
        match layout {
            PersistedTerminalSplitLayout::Pane { cwd } => {
                let seq = *next_seq;
                *next_seq = seq.saturating_add(1);
                spawn_pane(cwd.as_deref(), seq).map(Self::Pane)
            }
            PersistedTerminalSplitLayout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                if depth >= MAX_PERSISTED_SPLIT_DEPTH {
                    let seq = *next_seq;
                    *next_seq = seq.saturating_add(1);
                    return spawn_pane(None, seq).map(Self::Pane);
                }
                let built_first = Self::from_persisted(first, depth + 1, next_seq, spawn_pane);
                let built_second = Self::from_persisted(second, depth + 1, next_seq, spawn_pane);
                match (built_first, built_second) {
                    (Some(f), Some(s)) => {
                        let seq = *next_seq;
                        *next_seq = seq.saturating_add(1);
                        let runtime_axis = match axis {
                            PersistedSplitAxis::Horizontal => SplitAxis::Horizontal,
                            PersistedSplitAxis::Vertical => SplitAxis::Vertical,
                        };
                        Some(Self::Split {
                            split_id: format!("term-split-{seq}"),
                            axis: runtime_axis,
                            ratio: ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO),
                            first: Box::new(f),
                            second: Box::new(s),
                            container_span_px: Rc::new(Cell::new(600.0)),
                        })
                    }
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }
}

/// Computes `(rows, cols)` for `TIOCSWINSZ` from actual GPUI pixel bounds of a terminal pane.
pub fn compute_pty_grid_dims(
    width_px: f32,
    height_px: f32,
    pad_x_px: f32,
    pad_y_px: f32,
    cell_width_px: f32,
    line_height_px: f32,
) -> (u16, u16) {
    let inner_w = (width_px - pad_x_px).max(40.0);
    let inner_h = (height_px - pad_y_px).max(36.0);
    let cw = if cell_width_px > 1.0 {
        cell_width_px
    } else {
        7.8
    };
    let lh = if line_height_px > 1.0 {
        line_height_px
    } else {
        18.0
    };
    let cols = (inner_w / cw).floor().clamp(20.0, 400.0) as u16;
    let rows = (inner_h / lh).floor().clamp(4.0, 240.0) as u16;
    (rows, cols)
}

/// Extracts a clean auxiliary shell name (`zsh`, `bash`, `fish`, `pwsh`, `cmd`) for the header badge.
pub fn detect_shell_short_name(preferred_shell: Option<&str>) -> String {
    let candidate = preferred_shell
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| {
            if cfg!(target_os = "windows") {
                "cmd".to_string()
            } else {
                "sh".to_string()
            }
        });
    let first_token = if candidate.contains('\\') || candidate.contains('/') {
        let before_flag = candidate.split(" -").next().unwrap_or(&candidate).trim();
        before_flag.trim_matches('"').trim_matches('\'')
    } else {
        candidate.split_whitespace().next().unwrap_or(&candidate)
    };
    let last_seg = first_token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(first_token)
        .trim();
    let lower = last_seg.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower).trim();
    if stem.is_empty() {
        "sh".to_string()
    } else {
        stem.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compute_pty_grid_dims, detect_shell_short_name, effective_terminal_drawer_height,
        DEFAULT_TERMINAL_HEIGHT_PX,
    };
    use gpui_kit::gpui::px;

    #[test]
    fn effective_drawer_height_clamps_to_sixty_five_percent_with_160_floor() {
        assert_eq!(
            effective_terminal_drawer_height(px(800.), DEFAULT_TERMINAL_HEIGHT_PX),
            px(240.)
        );
        assert_eq!(effective_terminal_drawer_height(px(800.), 900), px(520.));
        assert_eq!(effective_terminal_drawer_height(px(200.), 80), px(160.));
    }

    #[test]
    fn compute_pty_grid_dims_scales_and_clamps_bounds() {
        let (rows, cols) = compute_pty_grid_dims(800.0, 260.0, 16.0, 16.0, 7.8, 18.0);
        assert_eq!(cols, 100);
        assert_eq!(rows, 13);

        let (min_r, min_c) = compute_pty_grid_dims(10.0, 10.0, 16.0, 16.0, 7.8, 18.0);
        assert!(min_r >= 4);
        assert!(min_c >= 20);
    }

    #[test]
    fn detect_shell_short_name_extracts_clean_basename() {
        assert_eq!(detect_shell_short_name(Some("/bin/zsh")), "zsh");
        assert_eq!(
            detect_shell_short_name(Some("/opt/homebrew/bin/fish -l")),
            "fish"
        );
        assert_eq!(
            detect_shell_short_name(Some("C:\\Program Files\\PowerShell\\7\\pwsh.exe -NoLogo")),
            "pwsh"
        );
    }

    #[test]
    fn binary_split_tree_supports_nested_splits_ratio_clamping_focus_cycle_and_collapse() {
        use super::{
            SplitAxis, TerminalPaneRuntime, TerminalWorkspaceTab, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO,
        };
        use std::collections::HashSet;

        let p1 = TerminalPaneRuntime::new_headless("pane-1".into(), "pty-1".into());
        let p2 = TerminalPaneRuntime::new_headless("pane-2".into(), "pty-2".into());
        let p3 = TerminalPaneRuntime::new_headless("pane-3".into(), "pty-3".into());

        let mut ws = TerminalWorkspaceTab::new_single("ws-1".into(), p1);
        assert_eq!(ws.root.pane_count(), 1);

        assert!(ws
            .root
            .split_pane("pane-1", "split-h".into(), SplitAxis::Horizontal, p2));
        assert_eq!(ws.root.pane_count(), 2);

        assert!(ws
            .root
            .split_pane("pane-2", "split-v".into(), SplitAxis::Vertical, p3));
        assert_eq!(ws.root.pane_count(), 3);

        assert_eq!(ws.root.cycle_pane_id("pane-1", 1), "pane-2");
        assert_eq!(ws.root.cycle_pane_id("pane-2", 1), "pane-3");
        assert_eq!(ws.root.cycle_pane_id("pane-3", 1), "pane-1");
        assert_eq!(ws.root.cycle_pane_id("pane-1", -1), "pane-3");

        assert!(ws.root.set_split_ratio("split-h", 0.99));
        if let super::TerminalSplitNode::Split { ratio, .. } = &ws.root {
            assert!((*ratio - MAX_SPLIT_RATIO).abs() < f32::EPSILON);
        }
        assert!(ws.root.set_split_ratio("split-h", 0.01));
        if let super::TerminalSplitNode::Split { ratio, .. } = &ws.root {
            assert!((*ratio - MIN_SPLIT_RATIO).abs() < f32::EPSILON);
        }

        ws.root = ws.root.close_pane("pane-2").expect("surviving root");
        assert_eq!(ws.root.pane_count(), 2);
        assert!(ws.root.find_pane("pane-2").is_none());
        assert!(ws.root.find_pane("pane-3").is_some());

        let mut alive = HashSet::new();
        alive.insert("pty-1");
        ws.root = ws.root.prune_missing_tabs(&alive).expect("pane-1 survives");
        assert_eq!(ws.root.pane_count(), 1);
        assert_eq!(ws.root.first_pane().pane_id, "pane-1");
    }

    #[test]
    fn persisted_split_tree_roundtrips_nested_axes_ratios_cwds_and_focus_index() {
        use super::{SplitAxis, TerminalPaneRuntime, TerminalSplitNode, TerminalWorkspaceTab};

        let p1 = TerminalPaneRuntime::new_headless("p1".into(), "tab-a".into());
        let p2 = TerminalPaneRuntime::new_headless("p2".into(), "tab-b".into());
        let p3 = TerminalPaneRuntime::new_headless("p3".into(), "tab-c".into());

        let mut ws = TerminalWorkspaceTab::new_single("ws-persist".into(), p1);
        assert!(ws
            .root
            .split_pane("p1", "sp-1".into(), SplitAxis::Horizontal, p2));
        assert!(ws.root.set_split_ratio("sp-1", 0.34));
        assert!(ws
            .root
            .split_pane("p2", "sp-2".into(), SplitAxis::Vertical, p3));
        assert!(ws.root.set_split_ratio("sp-2", 0.66));
        ws.focused_pane_id = "p3".into();

        let persisted = ws.to_persisted(&|tid| match tid {
            "tab-a" => Some("/repo/a".into()),
            "tab-b" => Some("/repo/b".into()),
            "tab-c" => Some("/repo/c".into()),
            _ => None,
        });
        assert_eq!(persisted.focused_leaf_index, 2);

        let mut seq = 10usize;
        let mut spawned_cwds = Vec::new();
        let restored =
            TerminalSplitNode::from_persisted(&persisted.root, 0, &mut seq, &mut |cwd, idx| {
                spawned_cwds.push(cwd.map(str::to_string));
                Some(TerminalPaneRuntime::new_headless(
                    format!("restored-{idx}"),
                    format!("pty-{idx}"),
                ))
            })
            .expect("restored tree");

        assert_eq!(restored.pane_count(), 3);
        assert_eq!(
            spawned_cwds,
            vec![
                Some("/repo/a".into()),
                Some("/repo/b".into()),
                Some("/repo/c".into()),
            ]
        );
        if let TerminalSplitNode::Split {
            axis,
            ratio,
            second,
            ..
        } = &restored
        {
            assert_eq!(*axis, SplitAxis::Horizontal);
            assert!((*ratio - 0.34).abs() < 1e-5);
            if let TerminalSplitNode::Split {
                axis: inner_axis,
                ratio: inner_ratio,
                ..
            } = second.as_ref()
            {
                assert_eq!(*inner_axis, SplitAxis::Vertical);
                assert!((*inner_ratio - 0.66).abs() < 1e-5);
            } else {
                panic!("expected nested vertical split");
            }
        } else {
            panic!("expected outer horizontal split");
        }
    }
}
