use gpui_kit::{
    component::{Theme, ThemeMode},
    Hsla, *,
};
use nsh_platform_gpui::{AdaptiveColor, App as NshApp, AppOptions, AppView, Appearance, Bundle};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

const MAX_CACHED_SURFACES: usize = 16;

pub fn init_ui_sets() {
    nsh_platform_gpui::set_ui_sets(vec![
        cnx_runtime::tools::nsh_ui::base_registry(),
        cnx_runtime::tools::nsh_ui::host_agent_registry(),
    ]);
}

fn to_nsh_hsla(c: Hsla) -> nsh_platform_gpui::Hsla {
    nsh_platform_gpui::Hsla {
        h: c.h,
        s: c.s,
        l: c.l,
        a: c.a,
    }
}

pub fn nsh_theme_from_gpui(theme: &Theme) -> (nsh_platform_gpui::Theme, Appearance) {
    let mut nsh = nsh_platform_gpui::Theme::default();
    let colors = &theme.colors;
    for (name, c) in [
        ("background", colors.background),
        ("foreground", colors.foreground),
        ("card", colors.group_box),
        ("card-foreground", colors.group_box_foreground),
        ("popover", colors.popover),
        ("popover-foreground", colors.popover_foreground),
        ("primary", colors.primary),
        ("primary-foreground", colors.primary_foreground),
        ("secondary", colors.secondary),
        ("secondary-foreground", colors.secondary_foreground),
        ("muted", colors.muted),
        ("muted-foreground", colors.muted_foreground),
        ("accent", colors.accent),
        ("accent-foreground", colors.accent_foreground),
        ("destructive", colors.danger),
        ("border", colors.border),
        ("input", colors.input),
        ("ring", colors.ring),
        ("chart-1", colors.chart_1),
        ("chart-2", colors.chart_2),
        ("chart-3", colors.chart_3),
        ("chart-4", colors.chart_4),
        ("chart-5", colors.chart_5),
    ] {
        nsh.set_color(name, AdaptiveColor::from(to_nsh_hsla(c)));
    }
    nsh.set_number("radius", f32::from(theme.radius));
    nsh.set_font(nsh_core::element::FONT_SANS, theme.font_family.to_string());
    nsh.set_font(
        nsh_core::element::FONT_MONO,
        theme.mono_font_family.to_string(),
    );
    let appearance = if matches!(theme.mode, ThemeMode::Dark) {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    (nsh, appearance)
}

fn hash_str(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

struct CachedSurface {
    key: String,
    compiled_hash: u64,
    last_dark: bool,
    view: Entity<AppView>,
}

#[derive(Default)]
pub struct NshSurfaceCache {
    entries: VecDeque<CachedSurface>,
    sidebar_bundles: HashMap<String, String>,
}

impl NshSurfaceCache {
    pub fn remember_sidebar_bundle(&mut self, id: &str, compiled_js: &str) {
        self.sidebar_bundles
            .insert(id.to_string(), compiled_js.to_string());
        if self.sidebar_bundles.len() > MAX_CACHED_SURFACES {
            let remove_key = self
                .sidebar_bundles
                .keys()
                .find(|k| k.as_str() != id)
                .cloned();
            if let Some(k) = remove_key {
                self.sidebar_bundles.remove(&k);
            }
        }
    }

    #[allow(dead_code)]
    pub fn sidebar_bundle(&self, id: &str) -> Option<&str> {
        self.sidebar_bundles.get(id).map(String::as_str)
    }

    pub fn get_or_create(
        &mut self,
        key: &str,
        compiled_js: &str,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Entity<AppView> {
        let compiled_hash = hash_str(compiled_js);
        let theme = Theme::global(cx);
        let is_dark = theme.is_dark();
        let (nsh_theme, appearance) = nsh_theme_from_gpui(theme);

        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            let entry = &mut self.entries[pos];
            let needs_reload = entry.compiled_hash != compiled_hash;
            let needs_theme = entry.last_dark != is_dark;
            if needs_reload || needs_theme {
                entry.compiled_hash = compiled_hash;
                entry.last_dark = is_dark;
                entry.view.update(cx, |v, cx| {
                    v.set_theme(Some(nsh_theme), cx);
                    v.set_appearance(appearance, cx);
                    if needs_reload {
                        v.load(NshApp::Js(Bundle::source(compiled_js.to_string())));
                    }
                });
            }
            return entry.view.clone();
        }

        if self.entries.len() >= MAX_CACHED_SURFACES {
            self.entries.pop_front();
        }

        let options = AppOptions {
            inline_root: true,
            ..AppOptions::default()
        };
        let view = cx.new(|cx| AppView::new(options, window, cx));
        view.update(cx, |v, cx| {
            v.set_theme(Some(nsh_theme), cx);
            v.set_appearance(appearance, cx);
            v.on_error(|msg| {
                tracing::error!(target: "nsh::surface", "NSH surface runtime error: {msg}");
            });
            v.load(NshApp::Js(Bundle::source(compiled_js.to_string())));
        });
        self.entries.push_back(CachedSurface {
            key: key.to_string(),
            compiled_hash,
            last_dark: is_dark,
            view: view.clone(),
        });
        view
    }
}
