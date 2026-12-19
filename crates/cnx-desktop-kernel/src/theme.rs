pub use cnx_protocol::ThemePreference;

/// Concentric inset margin around the main stage when a left navigation rail is visible,
pub const WORKBENCH_STAGE_INSET_PX: f32 = if cfg!(target_os = "windows") {
    6.0
} else {
    4.0
};

#[cfg(target_os = "macos")]
pub const UI_FONT_FAMILY: &str = ".SystemUIFont";
#[cfg(target_os = "windows")]
pub const UI_FONT_FAMILY: &str = "Segoe UI Variable Text";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const UI_FONT_FAMILY: &str = "Inter";

#[cfg(target_os = "macos")]
pub const MONO_FONT_FAMILY: &str = "SF Mono";
#[cfg(target_os = "windows")]
pub const MONO_FONT_FAMILY: &str = "Cascadia Mono";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const MONO_FONT_FAMILY: &str = "JetBrains Mono";

/// Canonical 5-step typography scale derived from the user's base UI font size (default `14px`).
/// Converges scattered ad-hoc fractional sizes onto a consistent optical hierarchy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    /// `11px` at `14px` base — badges, kbd keycaps, micro counters.
    pub caption: gpui_kit::Pixels,
    /// `12px` at `14px` base — secondary metadata, directory paths, table headers.
    pub meta: gpui_kit::Pixels,
    /// `13.5px–14px` at `14px` base — primary prose, list rows, controls.
    pub body: gpui_kit::Pixels,
    /// `16px` at `14px` base — card titles, dialog headers.
    pub title: gpui_kit::Pixels,
    /// `20px` at `14px` base — page / section display headings.
    pub heading: gpui_kit::Pixels,
}

impl TypeScale {
    pub fn from_base_px(base_px: f32) -> Self {
        use gpui_kit::px;
        let b = base_px.clamp(12.0, 20.0);
        Self {
            caption: px((b - 3.0).max(10.0)),
            meta: px((b - 2.0).max(11.0)),
            body: px(b),
            title: px(b + 2.0),
            heading: px(b + 6.0),
        }
    }
}

/// Enables OpenType tabular numerals (`tnum = 1`) so live timers, token counts,
/// latencies, and `+N / -M` diff counters never jitter horizontally.
pub fn tabular_nums() -> gpui_kit::FontFeatures {
    gpui_kit::FontFeatures::new([("tnum".parse().expect("valid OpenType tnum tag"), 1)])
}

/// `--shadow-composer-soft` (`0 1px 3px 4%` + `0 6px 18px 4%`, converted to GPUI Gaussian sigma).
pub fn composer_soft_shadows(is_dark: bool) -> Vec<gpui_kit::BoxShadow> {
    use gpui_kit::{hsla, px, BoxShadow};
    if is_dark {
        vec![
            BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.26)).blur_radius(px(2.)),
            BoxShadow::new(px(0.), px(8.), hsla(0., 0., 0., 0.32))
                .blur_radius(px(12.))
                .spread_radius(px(-2.)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.045)).blur_radius(px(1.5)),
            BoxShadow::new(px(0.), px(6.), hsla(0., 0., 0., 0.05))
                .blur_radius(px(9.))
                .spread_radius(px(-1.)),
        ]
    }
}

/// Subtle ambient shadow framing the concentric inner stage panel against the darker sidebar shell.
pub fn stage_frame_shadows(is_dark: bool) -> Vec<gpui_kit::BoxShadow> {
    use gpui_kit::{hsla, px, BoxShadow};
    if is_dark {
        vec![BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., 0.30)).blur_radius(px(6.))]
    } else {
        vec![BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.035)).blur_radius(px(4.))]
    }
}

/// Dual-layer floating elevation shadow for the `rounded-2xl` (`16px`) Toast stack,
pub fn toast_shadows(is_dark: bool) -> Vec<gpui_kit::BoxShadow> {
    use gpui_kit::{hsla, px, BoxShadow};
    if is_dark {
        vec![
            BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., 0.34)).blur_radius(px(4.)),
            BoxShadow::new(px(0.), px(12.), hsla(0., 0., 0., 0.44))
                .blur_radius(px(20.))
                .spread_radius(px(-2.)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.06)).blur_radius(px(3.)),
            BoxShadow::new(px(0.), px(10.), hsla(0., 0., 0., 0.10))
                .blur_radius(px(18.))
                .spread_radius(px(-2.)),
        ]
    }
}

#[derive(Clone, Copy)]
pub struct ThemeColors {
    pub root_bg: u32,
    pub sidebar_bg: u32,
    pub text_primary: u32,
    pub card_bg: u32,
    pub panel_bg: u32,
    pub toast_bg: u32,
    pub toast_border: u32,
    pub inline_code_bg: u32,
    pub link: u32,
    pub card_border: u32,
    pub card_user_bg: u32,
    pub dock_bg: u32,
    pub dock_border: u32,
    pub dock_border_active: u32,
    pub accent_green: u32,
    pub settings_border: u32,
    /// Reference `--color-hover`, distinct from the stronger selected surface.
    pub hover: u32,
    pub selected: u32,
    /// Reference `--color-menu-hover`, distinct from the alpha `selected` surface.
    pub menu_hover: u32,
    pub muted_foreground: u32,
    pub remote_foreground_muted: u32,
    /// Shared shortcut badges (`--color-tooltip-tag` and its foreground).
    pub shortcut_bg: u32,
    pub shortcut_foreground: u32,
    pub foreground_subtle: u32,
    pub foreground_subtlest: u32,
    pub workflow_bg: u32,
    /// RGBA surfaces, composited over the card rather than baked into gray.
    pub workflow_node_bg: u32,
    pub workflow_node_hover: u32,
    pub workflow_active: u32,
    pub workflow_error: u32,
    /// `--color-destructive-surface`: 10% light, 16% dark.
    pub destructive_surface: u32,
    /// `border-destructive/30` on the same destructive token.
    pub destructive_border: u32,
    pub workflow_connector: u32,
    pub workflow_avatars: [u32; 9],
    pub workspace_admission_unread: u32,
    pub progress_surface: u32,
    pub progress_foreground: u32,
    /// Distinct indigo/sky tokens for idle-queue automations (separate from green scheduled tasks).
    pub idle_task_surface: u32,
    pub idle_task_fg: u32,
    /// Theme-stable dark telemetry palette for the Remote Continuity Takeover panel.
    pub remote_continuity_bg: u32,
    pub remote_continuity_surface: u32,
    pub remote_continuity_border: u32,
    pub remote_continuity_fg: u32,
    pub remote_continuity_subtle: u32,
    /// 7-state semantic Git file tree palette (`--color-git-*`).
    pub git_modified: u32,
    pub git_added: u32,
    pub git_deleted: u32,
    pub git_renamed: u32,
    pub git_untracked: u32,
    /// RGBA muted alpha for ignored paths.
    pub git_ignored: u32,
    /// Collapsed ancestor folder dirty propagation dot (`--color-git-descendant`).
    pub git_descendant: u32,
    /// 6-slice + tail categorical palette for Usage Stats trend lines & donut ring.
    pub usage_chart_palette: [u32; 7],
    pub file_node_bg: u32,
    #[allow(dead_code)]
    pub file_node_hover: u32,
    pub file_node_fg: u32,
    pub skill_node_bg: u32,
    #[allow(dead_code)]
    pub skill_node_hover: u32,
    pub skill_node_fg: u32,
    pub command_node_bg: u32,
    #[allow(dead_code)]
    pub command_node_hover: u32,
    pub command_node_fg: u32,
    pub voice_input_surface: u32,
    pub voice_input_wave: u32,
    pub interaction_confirmation_surface: u32,
    pub interaction_confirmation_fg: u32,
    pub interaction_ask_fill: u32,
}

impl ThemeColors {
    pub fn light() -> Self {
        Self {
            root_bg: 0xfafafb,
            sidebar_bg: 0xf0f0f2,
            text_primary: 0x0d0d0d,
            card_bg: 0xffffff,
            panel_bg: 0xffffff,
            toast_bg: 0xffffff,
            toast_border: 0x0d0d0d1f,
            inline_code_bg: 0xe6e6e680,
            link: 0x0066dd,
            card_border: 0x0d0d0d1a,
            card_user_bg: 0x0d0d0d08,
            dock_bg: 0xffffff,
            dock_border: 0x0d0d0d1a,
            dock_border_active: 0x0d0d0d26,
            accent_green: 0x1e8a3e,
            settings_border: 0x0d0d0d1a,
            // Hover must stay perceptible on the sidebar shell (#f0f0f2),
            // stage (#fafafb) and cards (#ffffff) alike, so interaction tints
            // are translucent ink instead of near-identical opaque grays.
            hover: 0x0d0d0d14,
            selected: 0x0d0d0d1f,
            menu_hover: 0x0d0d0d14,
            muted_foreground: 0x0d0d0d9e,
            remote_foreground_muted: 0x595959,
            shortcut_bg: 0xe6e6e6,
            shortcut_foreground: 0x5c5c5c,
            foreground_subtle: 0x0d0d0d9e,
            foreground_subtlest: 0x0d0d0d66,
            workflow_bg: 0xfdfdfd,
            workflow_node_bg: 0x0d0d0d08,
            workflow_node_hover: 0x0d0d0d14,
            workflow_active: 0xe07b00,
            workflow_error: 0xe03131,
            destructive_surface: 0xe031311a,
            destructive_border: 0xe031314d,
            workflow_connector: 0xa7a7a7,
            workflow_avatars: [
                0x54b9a6, 0xf19d38, 0x6464ef, 0x885cf5, 0x3c82f6, 0xed712e, 0xeb4699, 0x5bc67a,
                0xea4045,
            ],
            workspace_admission_unread: 0x0ea5e9,
            progress_surface: 0x2563eb1a,
            progress_foreground: 0x1d4ed8,
            idle_task_surface: 0x4f46e51a,
            idle_task_fg: 0x4338ca,
            remote_continuity_bg: 0x15171e,
            remote_continuity_surface: 0x20232d,
            remote_continuity_border: 0xffffff22,
            remote_continuity_fg: 0xf8fafc,
            remote_continuity_subtle: 0x94a3b8,
            git_modified: 0xc97a00,
            git_added: 0x1e8a3e,
            git_deleted: 0xe03131,
            git_renamed: 0x0284c7,
            git_untracked: 0x16a34a,
            git_ignored: 0x0d0d0d61,
            git_descendant: 0xd97706,
            file_node_bg: 0x0284c718,
            file_node_hover: 0x0284c728,
            file_node_fg: 0x0369a1,
            skill_node_bg: 0x7c3aed18,
            skill_node_hover: 0x7c3aed28,
            skill_node_fg: 0x6d28d9,
            command_node_bg: 0xd9770618,
            command_node_hover: 0xd9770628,
            command_node_fg: 0xb45309,
            voice_input_surface: 0xe0f2fe,
            voice_input_wave: 0x0284c7,
            interaction_confirmation_surface: 0x1e8a3e1f,
            interaction_confirmation_fg: 0x166534,
            interaction_ask_fill: 0x1e8a3e40,
            usage_chart_palette: [
                0x2563eb, 0x16a34a, 0xd97706, 0x7c3aed, 0x0891b2, 0xdb2777, 0x64748b,
            ],
        }
    }

    pub fn dark() -> Self {
        // Outer shell/sidebar (#141416) < Main stage (#1b1b1e) < Side panel (#202024) < Cards/Composer (#2b2b2b),
        // paired with crisp high-contrast primary foreground (#ffffff).
        Self {
            root_bg: 0x1b1b1e,
            sidebar_bg: 0x141416,
            text_primary: 0xffffff,
            card_bg: 0x2b2b2b,
            panel_bg: 0x202024,
            toast_bg: 0x2f2f35,
            toast_border: 0xffffff24,
            inline_code_bg: 0x38383e8c,
            link: 0x80beff,
            card_border: 0xffffff1a,
            card_user_bg: 0xffffff0d,
            dock_bg: 0x2b2b2b,
            dock_border: 0xffffff1a,
            dock_border_active: 0xffffff26,
            accent_green: 0x46bf72,
            settings_border: 0xffffff1a,
            hover: 0xffffff1a,
            selected: 0xffffff2e,
            menu_hover: 0xffffff33,
            muted_foreground: 0xffffff9e,
            remote_foreground_muted: 0xb3b3b3,
            shortcut_bg: 0x363636,
            shortcut_foreground: 0xadadad,
            foreground_subtle: 0xffffff9e,
            foreground_subtlest: 0xffffff59,
            workflow_bg: 0x222226,
            workflow_node_bg: 0xffffff0d,
            workflow_node_hover: 0xffffff1a,
            workflow_active: 0xff8a30,
            workflow_error: 0xff5c5c,
            destructive_surface: 0xff5c5c29,
            destructive_border: 0xff5c5c4d,
            workflow_connector: 0x5a5a5a,
            workflow_avatars: [
                0x54b9a6, 0xf19d38, 0x6464ef, 0x885cf5, 0x3c82f6, 0xed712e, 0xeb4699, 0x5bc67a,
                0xea4045,
            ],
            workspace_admission_unread: 0x38bdf8,
            progress_surface: 0x3b82f629,
            progress_foreground: 0x93c5fd,
            idle_task_surface: 0x818cf829,
            idle_task_fg: 0xa5b4fc,
            remote_continuity_bg: 0x15171e,
            remote_continuity_surface: 0x20232d,
            remote_continuity_border: 0xffffff22,
            remote_continuity_fg: 0xf8fafc,
            remote_continuity_subtle: 0x94a3b8,
            git_modified: 0xf59e0b,
            git_added: 0x46bf72,
            git_deleted: 0xff5c5c,
            git_renamed: 0x38bdf8,
            git_untracked: 0x34d399,
            git_ignored: 0xffffff54,
            git_descendant: 0xfbbf24,
            file_node_bg: 0x38bdf824,
            file_node_hover: 0x38bdf836,
            file_node_fg: 0x7dd3fc,
            skill_node_bg: 0xa78bfa26,
            skill_node_hover: 0xa78bfa38,
            skill_node_fg: 0xc4b5fd,
            command_node_bg: 0xfbbf2424,
            command_node_hover: 0xfbbf2436,
            command_node_fg: 0xfcd34d,
            voice_input_surface: 0x082f49,
            voice_input_wave: 0x7dd3fc,
            interaction_confirmation_surface: 0x46bf7229,
            interaction_confirmation_fg: 0x6ee7b7,
            interaction_ask_fill: 0x46bf724d,
            usage_chart_palette: [
                0x60a5fa, 0x46bf72, 0xfbbf24, 0xa78bfa, 0x22d3ee, 0xf472b6, 0x94a3b8,
            ],
        }
    }

    pub fn semantic(&self, is_dark: bool) -> SemanticColors {
        use gpui_kit::gpui::{rgb, rgba};
        SemanticColors {
            surface: rgb(self.root_bg).into(),
            panel_surface: rgb(self.panel_bg).into(),
            border_subtle: rgba(self.card_border).into(),
            border: rgba(self.dock_border_active).into(),
            active_row: rgba(self.selected).into(),
            hover_row: rgba(self.hover).into(),
            text: rgb(self.text_primary).into(),
            text_muted: rgba(self.muted_foreground).into(),
            link: rgb(self.link).into(),
            warning_text: rgb(self.workflow_active).into(),
            warning_surface: rgba(if is_dark { 0xff8a3024 } else { 0xe07b0018 }).into(),
            warning_border: rgba(if is_dark { 0xff8a304d } else { 0xe07b0045 }).into(),
            success_text: rgb(self.accent_green).into(),
            success_surface: rgba(if is_dark { 0x46bf7224 } else { 0x1e8a3e18 }).into(),
            success_border: rgba(if is_dark { 0x46bf724d } else { 0x1e8a3e45 }).into(),
            danger_text: rgb(self.workflow_error).into(),
            danger_surface: rgba(self.destructive_surface).into(),
            danger_border: rgba(self.destructive_border).into(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct SemanticColors {
    pub surface: gpui_kit::Hsla,
    pub panel_surface: gpui_kit::Hsla,
    pub border_subtle: gpui_kit::Hsla,
    pub border: gpui_kit::Hsla,
    pub active_row: gpui_kit::Hsla,
    pub hover_row: gpui_kit::Hsla,
    pub text: gpui_kit::Hsla,
    pub text_muted: gpui_kit::Hsla,
    pub link: gpui_kit::Hsla,
    pub warning_text: gpui_kit::Hsla,
    pub warning_surface: gpui_kit::Hsla,
    pub warning_border: gpui_kit::Hsla,
    pub success_text: gpui_kit::Hsla,
    pub success_surface: gpui_kit::Hsla,
    pub success_border: gpui_kit::Hsla,
    pub danger_text: gpui_kit::Hsla,
    pub danger_surface: gpui_kit::Hsla,
    pub danger_border: gpui_kit::Hsla,
}

#[cfg(test)]
mod tests {
    use super::{composer_soft_shadows, ThemeColors, TypeScale};

    fn luma(rgb_hex: u32) -> f32 {
        let r = ((rgb_hex >> 16) & 0xff) as f32;
        let g = ((rgb_hex >> 8) & 0xff) as f32;
        let b = (rgb_hex & 0xff) as f32;
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    #[test]
    fn dark_and_light_palettes_enforce_concentric_luminance_elevation() {
        let dark = ThemeColors::dark();
        assert!(
            luma(dark.sidebar_bg) < luma(dark.root_bg),
            "dark sidebar shell must be deeper than main stage"
        );
        assert!(
            luma(dark.root_bg) < luma(dark.panel_bg),
            "dark main stage must sit below side panel"
        );
        assert!(
            luma(dark.panel_bg) < luma(dark.card_bg),
            "dark interactive cards/composer must float above panels"
        );
        assert!(
            luma(dark.text_primary) > 235.0,
            "dark primary ink must stay crisp white"
        );

        let light = ThemeColors::light();
        assert!(
            luma(light.sidebar_bg) < luma(light.root_bg),
            "light sidebar shell must frame brighter inner stage"
        );
        assert!(luma(light.root_bg) <= luma(light.card_bg));
        assert_eq!(composer_soft_shadows(false).len(), 2);
        assert_eq!(composer_soft_shadows(true).len(), 2);

        let scale = TypeScale::from_base_px(14.0);
        assert_eq!(f32::from(scale.caption), 11.0);
        assert_eq!(f32::from(scale.meta), 12.0);
        assert_eq!(f32::from(scale.body), 14.0);
        assert_eq!(f32::from(scale.title), 16.0);
    }

    /// Composites an `0xRRGGBBAA` tint over an opaque `0xRRGGBB` surface.
    fn composite(tint: u32, surface: u32) -> (f32, f32, f32) {
        let a = ((tint & 0xff) as f32) / 255.0;
        let channel = |shift: u32| {
            let fg = ((tint >> (shift + 8)) & 0xff) as f32;
            let bg = ((surface >> shift) & 0xff) as f32;
            fg * a + bg * (1.0 - a)
        };
        (channel(16), channel(8), channel(0))
    }

    #[test]
    fn composite_reads_rgba_tint_over_rgb_surface() {
        assert_eq!(composite(0x123456ff, 0xabcdef), (18., 52., 86.));
        assert_eq!(composite(0x12345600, 0xabcdef), (171., 205., 239.));
    }

    fn luma_of(rgb: (f32, f32, f32)) -> f32 {
        0.2126 * rgb.0 + 0.7152 * rgb.1 + 0.0722 * rgb.2
    }

    #[test]
    fn hover_tokens_are_visible_on_every_surface() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            let surfaces = [
                ("sidebar", colors.sidebar_bg),
                ("stage", colors.root_bg),
                ("card", colors.card_bg),
            ];
            for (name, surface) in surfaces {
                let base = luma(surface);
                let hover = luma_of(composite(colors.hover, surface));
                assert!(
                    (hover - base).abs() >= 8.0,
                    "hover delta {:.1} on {name} is too faint",
                    (hover - base).abs()
                );
                // Ghost buttons paint `accent` in light mode and half of it in
                // dark mode; both must still read as a visible change.
                let light = luma(colors.root_bg) > 128.0;
                let a = ((colors.menu_hover & 0xff) as f32 / 255.0) * if light { 1.0 } else { 0.5 };
                let tint = (colors.menu_hover & 0xffffff00) | (a * 255.0).round() as u32;
                let ghost = luma_of(composite(tint, surface));
                assert!(
                    (ghost - base).abs() >= 8.0,
                    "ghost hover delta {:.1} on {name} is too faint",
                    (ghost - base).abs()
                );
                let selected = luma_of(composite(colors.selected, surface));
                assert!(
                    (selected - base).abs() > (hover - base).abs() - 0.5,
                    "selected must not be weaker than hover on {name}"
                );
            }
        }
    }

    #[test]
    fn shortcut_badges_follow_tooltip_tag_palette() {
        assert_eq!(ThemeColors::light().shortcut_bg, 0xe6e6e6);
        assert_eq!(ThemeColors::light().shortcut_foreground, 0x5c5c5c);
        assert_eq!(ThemeColors::dark().shortcut_bg, 0x363636);
        assert_eq!(ThemeColors::dark().shortcut_foreground, 0xadadad);
    }

    #[test]
    fn settings_back_text_uses_opaque_remote_foreground_tokens() {
        assert_eq!(ThemeColors::light().remote_foreground_muted, 0x595959);
        assert_eq!(ThemeColors::dark().remote_foreground_muted, 0xb3b3b3);
    }

    #[test]
    fn destructive_tokens_follow_theme_cascade() {
        let light = ThemeColors::light();
        assert_eq!(light.card_border, 0x0d0d0d1a);
        assert_eq!(light.workflow_error, 0xe03131);
        assert_eq!(light.destructive_surface, 0xe031311a);
        assert_eq!(light.destructive_border, 0xe031314d);

        let dark = ThemeColors::dark();
        assert_eq!(dark.card_border, 0xffffff1a);
        assert_eq!(dark.workflow_error, 0xff5c5c);
        assert_eq!(dark.destructive_surface, 0xff5c5c29);
        assert_eq!(dark.destructive_border, 0xff5c5c4d);
    }

    #[test]
    fn idle_task_and_remote_continuity_tokens_preserve_semantic_separation() {
        let light = ThemeColors::light();
        let dark = ThemeColors::dark();
        assert_ne!(light.idle_task_fg, light.accent_green);
        assert_ne!(dark.idle_task_fg, dark.accent_green);
        assert_eq!(light.remote_continuity_bg, dark.remote_continuity_bg);
        assert_eq!(light.remote_continuity_fg, dark.remote_continuity_fg);
        assert!(luma(light.remote_continuity_bg) < 35.0);
    }
}
