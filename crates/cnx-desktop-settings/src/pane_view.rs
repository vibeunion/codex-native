//! Independent GPUI entity sub-view (`SettingsPaneView`) for the responsive desktop settings center,
//! owning the left/compact/ultra-narrow navigation rail, Essential/Expert mode toggle, bilingual
//! search results surface, and footer, while decoupling root mutations via `SettingsPaneHost` & `ShellKernel`.

use crate::buttons::{
    back_button as settings_back_button, nav_content as settings_nav_content,
    section_button as settings_section_button,
};
use crate::command_motion::{
    card, settings_frame, settings_group_label, settings_input, settings_title, CommandKind,
    SettingsCommand,
};
use crate::field_motion::SettingsField;
use crate::navigation::{
    settings_compact_rail_width, settings_nav_groups, settings_uses_stacked_top_rail,
    SettingsSection,
};
use crate::search_index::{
    filter_settings_search, section_search_match_counts, SettingsSearchEntry,
};
use cnx_app::i18n::Language;
use cnx_desktop_kernel::{
    epochs::{should_wake_sub_view, DomainRenderEpochs},
    theme::{self, ThemeColors},
    ShellKernel, ShellSnapshot,
};
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Icon, Selectable, Sizable, StyledExt, Theme};
use gpui_kit::gpui::{
    self, div, px, rgb, rgba, AnyElement, App, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_kit::prelude::FluentBuilder;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub struct SettingsChromeSnapshot {
    pub active_section: SettingsSection,
    pub search_query: String,
    pub search_input: Entity<InputState>,
    pub expert_mode: bool,
    pub reduced_motion: bool,
    pub settings_error: String,
    /// True while desktop-state persistence is failing, so the footer never claims auto-save is
    /// healthy on the same screen as the save-failure banner.
    pub save_failed: bool,
    pub app_version: &'static str,
}

/// Narrow view-level host contract implemented by the root shell entity so `SettingsPaneView`
/// can observe `DOMAIN_SETTINGS` epoch bumps, record `SubViewKind::SettingsPane` telemetry,
/// render the responsive settings navigation/search chrome, and delegate section bodies
/// without depending on `cnx-desktop`.
pub trait SettingsPaneHost: 'static {
    fn settings_epoch_gate(&self) -> (bool, DomainRenderEpochs);
    fn record_settings_wake_decision(&self, woke: bool);
    fn record_settings_render_sample(&self, elapsed: Duration, now: Instant);
    fn prepare_settings_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>)
    where
        Self: Sized;
    fn settings_chrome_snapshot(&self, cx: &App) -> SettingsChromeSnapshot;
    fn close_settings_via_host(&mut self, window: &mut Window, cx: &mut Context<Self>)
    where
        Self: Sized;
    fn set_expert_mode_via_host(&mut self, expert_mode: bool, cx: &mut Context<Self>)
    where
        Self: Sized;
    fn select_settings_section_via_host(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        Self: Sized;
    fn clear_settings_search_via_host(&mut self, window: &mut Window, cx: &mut Context<Self>)
    where
        Self: Sized;
    fn jump_to_search_entry_via_host(
        &mut self,
        entry: &'static SettingsSearchEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        Self: Sized;
    fn render_window_caption_controls(&self, window: &Window, colors: &ThemeColors) -> AnyElement;
    fn render_settings_section_body(
        &mut self,
        section: SettingsSection,
        narrow: bool,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement
    where
        Self: Sized;
}

trait ErasedSettingsSurface {
    fn render_frame(
        &self,
        shell: &ShellSnapshot,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
    fn record_render_sample(&self, elapsed: Duration, now: Instant, cx: &App);
}

struct TypedSettingsSurface<H: SettingsPaneHost> {
    host: Entity<H>,
}

impl<H: SettingsPaneHost> TypedSettingsSurface<H> {
    fn render_footer(
        &self,
        shell: &ShellSnapshot,
        app_version: &'static str,
        save_failed: bool,
        c: &ThemeColors,
    ) -> AnyElement {
        div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgba(c.settings_border))
            .px(px(16.))
            .py(px(12.))
            .h_flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(shell.ui_text_px(12.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(format!("Codex Native v{app_version}")),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(if save_failed {
                        c.workflow_error
                    } else {
                        c.accent_green
                    }))
                    .child(
                        if save_failed {
                            shell.tr("保存失败", "Save failing")
                        } else {
                            shell.tr("自动保存", "Auto-save")
                        }
                        .to_string(),
                    ),
            )
            .into_any_element()
    }

    fn render_ultra_narrow_top_rail(
        &self,
        shell: &ShellSnapshot,
        chrome: &SettingsChromeSnapshot,
        search_active: bool,
        section_hit_counts: &HashMap<SettingsSection, usize>,
        caption_controls: AnyElement,
        c: &ThemeColors,
    ) -> AnyElement {
        let language = if shell.chinese {
            Language::Chinese
        } else {
            Language::English
        };
        let left_pad = if cfg!(target_os = "macos") { 78. } else { 12. };
        let mut strip = div()
            .id("settings-top-category-rail")
            .w_full()
            .h_flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .pb(px(8.))
            .overflow_x_scroll();
        let mut idx = 0usize;
        for (_, sections) in settings_nav_groups() {
            for &section in sections {
                let pill_idx = idx;
                idx += 1;
                let label = section.label(language);
                let hit_badge = section_hit_counts.get(&section).copied().unwrap_or(0);
                let selected = !search_active
                    && (chrome.active_section == section
                        || (section == SettingsSection::General
                            && chrome.active_section == SettingsSection::Appearance)
                        || (section == SettingsSection::Activity
                            && chrome.active_section == SettingsSection::AgentConfig));
                let pill_text = if hit_badge > 0 {
                    format!("{label} ({hit_badge})")
                } else {
                    label.to_string()
                };
                let host_select = self.host.clone();
                strip = strip.child(
                    Button::new(format!("settings-top-pill-{pill_idx}"))
                        .small()
                        .ghost()
                        .selected(selected)
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(8.))
                        .flex_shrink_0()
                        .child(Icon::new(section.icon()).size(px(13.)))
                        .child(pill_text)
                        .on_click(move |_, window, cx| {
                            host_select.update(cx, |h, cx| {
                                h.select_settings_section_via_host(section, window, cx);
                            });
                        }),
                );
            }
        }

        let host_back = self.host.clone();
        div()
            .w_full()
            .v_flex()
            .flex_shrink_0()
            .bg(rgb(c.sidebar_bg))
            .border_b_1()
            .border_color(rgba(c.settings_border))
            .child(
                div()
                    .h(px(46.))
                    .w_full()
                    .pl(px(left_pad))
                    .pr(px(8.))
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("settings-back-narrow")
                            .small()
                            .ghost()
                            .h(px(28.))
                            .px(px(8.))
                            .child(Icon::new(Glyph::ArrowLeft).size(px(14.)))
                            .child(shell.tr("返回会话", "Back").to_string())
                            .on_click(move |_, window, cx| {
                                host_back.update(cx, |h, cx| {
                                    h.close_settings_via_host(window, cx);
                                });
                            }),
                    )
                    .child(
                        div()
                            .id("settings-narrow-titlebar-drag")
                            .h_full()
                            .flex_1()
                            .window_control_area(gpui::WindowControlArea::Drag),
                    )
                    .child(caption_controls),
            )
            .child(strip)
            .into_any_element()
    }

    fn render_search_results(
        &self,
        shell: &ShellSnapshot,
        query: &str,
        hits: &[&'static SettingsSearchEntry],
        c: &ThemeColors,
    ) -> AnyElement {
        let is_zh = shell.chinese;
        let language = if is_zh {
            Language::Chinese
        } else {
            Language::English
        };
        let font_size = shell.ui_text_px(14.);
        let small_size = shell.ui_text_px(12.);

        let header_text = if is_zh {
            format!("找到 {} 项与 “{}” 匹配的设置", hits.len(), query.trim())
        } else {
            format!("{} setting(s) matching \"{}\"", hits.len(), query.trim())
        };

        let host_clear = self.host.clone();
        let mut container = div().v_flex().w_full().gap(px(16.)).child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(small_size)
                        .text_color(rgba(c.muted_foreground))
                        .child(header_text),
                )
                .child(
                    Button::new("settings-search-clear-btn")
                        .ghost()
                        .small()
                        .h(px(28.))
                        .rounded(px(6.))
                        .child(shell.tr("清除搜索", "Clear search").to_string())
                        .on_click(move |_, window, cx| {
                            host_clear.update(cx, |h, cx| {
                                h.clear_settings_search_via_host(window, cx);
                            });
                        }),
                ),
        );

        if hits.is_empty() {
            return container
                .child(
                    card(c).child(
                        div()
                            .px(px(20.))
                            .py(px(28.))
                            .v_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Icon::new(Glyph::Search)
                                    .size(px(20.))
                                    .text_color(rgba(c.foreground_subtlest)),
                            )
                            .child(
                                div()
                                    .text_size(font_size)
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(
                                        shell
                                            .tr("未找到匹配的设置项", "No matching settings found")
                                            .to_string(),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(small_size)
                                    .text_color(rgba(c.muted_foreground))
                                    .child(
                                        shell
                                            .tr(
                                                "试试输入“字号”、“终端”、“热力图”、“MCP”、“Hook”或“代理”。",
                                                "Try keywords like \"font\", \"terminal\", \"heatmap\", \"MCP\", \"hook\", or \"proxy\".",
                                            )
                                            .to_string(),
                                    ),
                            ),
                    ),
                )
                .into_any_element();
        }

        let ordered_sections = [
            SettingsSection::General,
            SettingsSection::Providers,
            SettingsSection::Shortcuts,
            SettingsSection::AgentCapabilities,
            SettingsSection::Subagents,
            SettingsSection::Activity,
        ];

        for sec in ordered_sections {
            let group_hits: Vec<&'static SettingsSearchEntry> = hits
                .iter()
                .copied()
                .filter(|e| e.nav_section == sec)
                .collect();
            if group_hits.is_empty() {
                continue;
            }

            let mut group_card = card(c);
            for (idx, entry) in group_hits.into_iter().enumerate() {
                let title = if is_zh {
                    entry.title_zh
                } else {
                    entry.title_en
                };
                let desc = if is_zh { entry.desc_zh } else { entry.desc_en };
                let crumb = if is_zh {
                    entry.breadcrumb_zh
                } else {
                    entry.breadcrumb_en
                };
                if idx > 0 {
                    group_card =
                        group_card.child(div().h(px(1.)).w_full().bg(rgba(c.settings_border)));
                }
                let host_jump = self.host.clone();
                group_card = group_card.child(
                    div()
                        .id(SharedString::from(format!(
                            "settings-search-hit-{}",
                            entry.id
                        )))
                        .w_full()
                        .px(px(16.))
                        .py(px(12.))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(c.hover)))
                        .on_click(move |_, window, cx| {
                            host_jump.update(cx, |h, cx| {
                                h.jump_to_search_entry_via_host(entry, window, cx);
                            });
                        })
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(5.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(crumb),
                                        )
                                        .child(
                                            div()
                                                .text_size(font_size)
                                                .font_medium()
                                                .text_color(rgb(c.text_primary))
                                                .child(title),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(small_size)
                                        .text_color(rgba(c.muted_foreground))
                                        .child(desc),
                                ),
                        )
                        .child(
                            Icon::new(Glyph::ChevronRight)
                                .size(px(15.))
                                .flex_shrink_0()
                                .text_color(rgba(c.foreground_subtlest)),
                        ),
                );
            }

            container = container.child(
                div()
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .px(px(4.))
                            .text_size(small_size)
                            .font_semibold()
                            .text_color(rgba(c.foreground_subtle))
                            .child(sec.label(language)),
                    )
                    .child(group_card),
            );
        }

        container.into_any_element()
    }
}

impl<H: SettingsPaneHost> ErasedSettingsSurface for TypedSettingsSurface<H> {
    fn render_frame(
        &self,
        shell: &ShellSnapshot,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.host.update(cx, |h, cx| {
            h.prepare_settings_inputs(window, cx);
        });
        let chrome = self.host.read(cx).settings_chrome_snapshot(cx);
        let caption_controls = self.host.read(cx).render_window_caption_controls(window, c);
        let language = if shell.chinese {
            Language::Chinese
        } else {
            Language::English
        };

        let viewport_w = window.viewport_size().width;
        let compact = viewport_w < px(1024.);
        let narrow = viewport_w < px(640.);
        let stacked_top_rail = settings_uses_stacked_top_rail(viewport_w);
        let search_active = !chrome.search_query.trim().is_empty();
        let search_hits = if search_active {
            filter_settings_search(&chrome.search_query)
        } else {
            Vec::new()
        };
        let section_hit_counts = if search_active {
            section_search_match_counts(&search_hits)
        } else {
            HashMap::new()
        };

        let compact_rail_w = settings_compact_rail_width(cfg!(target_os = "macos"));
        let host_back = self.host.clone();
        let back_label: &'static str = if shell.chinese { "返回" } else { "Back" };
        let search_aria: &'static str = if shell.chinese {
            "搜索所有设置项"
        } else {
            "Search settings"
        };
        let essential_tip: &'static str = if shell.chinese {
            "仅展示日常核心设置；所有高级项仍可通过上方搜索框直接命中"
        } else {
            "Show core daily settings; all expert options remain 100% searchable"
        };

        let mut navigation = div()
            .v_flex()
            .w(px(if compact { compact_rail_w } else { 268. }))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(c.sidebar_bg))
            .child(
                div()
                    .id("settings-nav-titlebar-drag")
                    .h(px(48.))
                    .w_full()
                    .window_control_area(gpui::WindowControlArea::Drag),
            )
            .child(
                div()
                    .px(px(8.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .child(SettingsCommand::new(
                        "settings-back",
                        settings_back_button(back_label, compact, shell.ui_text_px(14.), c, cx)
                            .on_click(move |_, window, cx| {
                                host_back.update(cx, |h, cx| {
                                    h.close_settings_via_host(window, cx);
                                });
                            }),
                        CommandKind::Back,
                        c,
                        chrome.reduced_motion,
                    )),
            )
            .when(!compact, |nav| {
                let expert_mode = chrome.expert_mode;
                let host_ess = self.host.clone();
                let host_exp = self.host.clone();
                nav.child(
                    div()
                        .px(px(12.))
                        .pb(px(10.))
                        .v_flex()
                        .gap(px(8.))
                        .child(SettingsField::new(
                            &chrome.search_input,
                            settings_input(
                                Input::new(&chrome.search_input),
                                px(32.),
                                shell.ui_text_px(13.),
                                c,
                            )
                            .w_full()
                            .aria_label(search_aria),
                            c,
                            chrome.reduced_motion,
                        ))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .p(px(2.))
                                .gap(px(2.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .bg(rgba(c.card_user_bg))
                                .child(
                                    Button::new("settings-mode-essential")
                                        .ghost()
                                        .xsmall()
                                        .flex_1()
                                        .selected(!expert_mode)
                                        .tooltip(essential_tip)
                                        .child(shell.tr("精简视图", "Essential").to_string())
                                        .on_click(move |_, _, cx| {
                                            host_ess.update(cx, |h, cx| {
                                                h.set_expert_mode_via_host(false, cx);
                                            });
                                        }),
                                )
                                .child(
                                    Button::new("settings-mode-expert")
                                        .ghost()
                                        .xsmall()
                                        .flex_1()
                                        .selected(expert_mode)
                                        .child(shell.tr("专家视图", "Expert").to_string())
                                        .on_click(move |_, _, cx| {
                                            host_exp.update(cx, |h, cx| {
                                                h.set_expert_mode_via_host(true, cx);
                                            });
                                        }),
                                ),
                        ),
                )
            });

        let mut nav_items = div()
            .id("settings-nav")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(12.))
            .gap(px(16.));
        let groups = settings_nav_groups();
        let mut index = 0usize;
        for (group_index, (group_id, sections)) in groups.into_iter().enumerate() {
            let group_label: &'static str = match (group_id, shell.chinese) {
                ("basics", true) => "基础设置",
                ("basics", false) => "Basics",
                ("agent-capabilities", true) => "智能体与扩展",
                ("agent-capabilities", false) => "Agent & Extensions",
                (_, true) => "系统与数据",
                (_, false) => "System & Data",
            };
            let mut group_view =
                div()
                    .v_flex()
                    .gap(px(4.))
                    .when(compact && group_index > 0, |group| {
                        group
                            .border_t(px(1.))
                            .border_color(rgba(c.settings_border))
                            .pt(px(12.))
                    });
            if !compact {
                group_view =
                    group_view.child(settings_group_label(group_label, shell.ui_text_px(14.), c));
            }
            let mut rendered_in_group = 0usize;
            for &section in sections {
                let currently_active = chrome.active_section == section;
                if !chrome.expert_mode
                    && !search_active
                    && !section.is_essential()
                    && !currently_active
                {
                    continue;
                }
                rendered_in_group += 1;
                let item_index = index;
                index += 1;
                let label = section.label(language);
                let hit_badge = section_hit_counts.get(&section).copied().unwrap_or(0);
                let selected = !search_active
                    && (chrome.active_section == section
                        || (section == SettingsSection::General
                            && chrome.active_section == SettingsSection::Appearance)
                        || (section == SettingsSection::Activity
                            && chrome.active_section == SettingsSection::AgentConfig));
                let id = format!("settings-section-{item_index}");
                let nav_inner = if !compact && hit_badge > 0 {
                    settings_nav_content(label, section.icon(), false, shell.ui_text_px(14.))
                        .justify_between()
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(5.))
                                .bg(rgba(c.selected))
                                .text_size(px(10.5))
                                .font_family(theme::MONO_FONT_FAMILY)
                                .font_features(theme::tabular_nums())
                                .text_color(rgb(c.link))
                                .child(hit_badge.to_string()),
                        )
                } else {
                    settings_nav_content(label, section.icon(), compact, shell.ui_text_px(14.))
                };
                let host_sec = self.host.clone();
                let button =
                    settings_section_button(id.clone(), label, compact, nav_inner, selected, c, cx)
                        .on_click(move |_, window, cx| {
                            host_sec.update(cx, |h, cx| {
                                h.select_settings_section_via_host(section, window, cx);
                            });
                        });
                group_view = group_view.child(SettingsCommand::new(
                    id,
                    button,
                    CommandKind::Navigation { selected },
                    c,
                    chrome.reduced_motion,
                ));
            }
            if rendered_in_group > 0 {
                nav_items = nav_items.child(group_view);
            }
        }
        if !chrome.expert_mode && !search_active && !compact {
            let host_pill = self.host.clone();
            nav_items = nav_items.child(
                div().px(px(4.)).child(
                    Button::new("settings-expand-expert-pill")
                        .ghost()
                        .xsmall()
                        .w_full()
                        .child(
                            shell
                                .tr(
                                    "展开专家设置（策略护栏 / 子智能体 / 审计统计）",
                                    "Show Expert Sections (Guardrails / Subagents / Analytics)",
                                )
                                .to_string(),
                        )
                        .on_click(move |_, _, cx| {
                            host_pill.update(cx, |h, cx| {
                                h.set_expert_mode_via_host(true, cx);
                            });
                        }),
                ),
            );
        }
        navigation = navigation.child(nav_items);
        if !compact {
            navigation = navigation.child(self.render_footer(
                shell,
                chrome.app_version,
                chrome.save_failed,
                c,
            ));
        }

        let content_inset = if cfg!(target_os = "windows") { 6. } else { 4. };
        let page_title: &'static str = if search_active {
            if shell.chinese {
                "搜索设置"
            } else {
                "Search Settings"
            }
        } else {
            chrome.active_section.label(language)
        };
        let content = if search_active {
            self.render_search_results(shell, &chrome.search_query, &search_hits, c)
        } else {
            self.host.update(cx, |h, cx| {
                h.render_settings_section_body(chrome.active_section, narrow, c, window, cx)
            })
        };

        let effective_inset = if stacked_top_rail { 0. } else { content_inset };
        let body_px = if stacked_top_rail {
            12.
        } else if compact {
            16.
        } else {
            32.
        };
        let top_header = if stacked_top_rail {
            self.render_ultra_narrow_top_rail(
                shell,
                &chrome,
                search_active,
                &section_hit_counts,
                caption_controls,
                c,
            )
        } else {
            div()
                .h(px(48.))
                .w_full()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .child(
                    div()
                        .id("settings-content-titlebar-drag")
                        .h_full()
                        .flex_1()
                        .window_control_area(gpui::WindowControlArea::Drag),
                )
                .child(caption_controls)
                .into_any_element()
        };

        let root = settings_frame(shell.ui_text_px(14.), c)
            .when(!stacked_top_rail, |frame| frame.child(navigation))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(px(effective_inset))
                    .pb(px(effective_inset))
                    .pt(px(effective_inset))
                    .child(
                        div()
                            .v_flex()
                            .size_full()
                            .min_h_0()
                            .when(!stacked_top_rail, |panel| {
                                panel
                                    .rounded(px(12.))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                            })
                            .bg(rgb(c.root_bg))
                            .child(top_header)
                            .child(
                                div()
                                    .id("settings-scroll")
                                    .overflow_y_scroll()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .child(
                                        div()
                                            .v_flex()
                                            .mx_auto()
                                            .w_full()
                                            .max_w(px(896.))
                                            .px(px(body_px))
                                            .pb(px(if compact { 32. } else { 40. }))
                                            .gap(px(28.))
                                            .when(compact, |col| {
                                                col.child(SettingsField::new(
                                                    &chrome.search_input,
                                                    settings_input(
                                                        Input::new(&chrome.search_input),
                                                        px(32.),
                                                        shell.ui_text_px(13.),
                                                        c,
                                                    )
                                                    .w_full()
                                                    .aria_label(search_aria),
                                                    c,
                                                    chrome.reduced_motion,
                                                ))
                                            })
                                            .child(settings_title(
                                                page_title,
                                                compact,
                                                shell.ui_text_px(14.),
                                            ))
                                            .when(!chrome.settings_error.is_empty(), |view| {
                                                view.child(
                                                    div()
                                                        .px(px(12.))
                                                        .py(px(8.))
                                                        .rounded(px(8.))
                                                        .border_1()
                                                        .border_color(rgba(c.workflow_error))
                                                        .bg(rgba(c.card_user_bg))
                                                        .text_size(shell.ui_text_px(12.))
                                                        .text_color(rgb(c.workflow_error))
                                                        .child(chrome.settings_error.clone()),
                                                )
                                            })
                                            .child(content),
                                    ),
                            ),
                    ),
            );
        root.into_any_element()
    }

    fn record_render_sample(&self, elapsed: Duration, now: Instant, cx: &App) {
        self.host
            .read(cx)
            .record_settings_render_sample(elapsed, now);
    }
}

/// Independent GPUI entity sub-view for the full-window settings center.
/// Gated by `DOMAIN_SETTINGS` so background transcript token streaming and PTY updates
/// never wake the settings surface, and settings interactions isolate their own frame telemetry.
pub struct SettingsPaneView {
    shell_kernel: Entity<ShellKernel>,
    surface: Box<dyn ErasedSettingsSurface>,
    last_seen_epochs: (u64, u64),
}

impl SettingsPaneView {
    pub fn new<H: SettingsPaneHost>(
        host: Entity<H>,
        shell_kernel: Entity<ShellKernel>,
        initial_epochs: (u64, u64),
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&host, |this, host, cx| {
            let (gate_active, cur) = host.read(cx).settings_epoch_gate();
            let decision = should_wake_sub_view(
                gate_active,
                cur.root_broadcast,
                cur.settings,
                &mut this.last_seen_epochs,
            );
            if gate_active {
                host.read(cx).record_settings_wake_decision(decision);
            }
            if decision {
                cx.notify();
            }
        })
        .detach();
        Self {
            shell_kernel,
            surface: Box::new(TypedSettingsSurface { host }),
            last_seen_epochs: initial_epochs,
        }
    }

    pub fn shell_kernel(&self) -> &Entity<ShellKernel> {
        &self.shell_kernel
    }
}

impl Render for SettingsPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = Instant::now();
        let shell = self.shell_kernel.read(cx).snapshot().clone();
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let el = self.surface.render_frame(&shell, &colors, window, cx);
        let now = Instant::now();
        self.surface
            .record_render_sample(now.saturating_duration_since(t0), now, cx);
        el
    }
}
