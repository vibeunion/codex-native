use super::{Glyph, ThemeColors};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{div, px, relative, rgba, Div, ElementId, ParentElement, Pixels, Styled};

pub(super) const ACTION_SIZE: Pixels = px(28.);
pub(super) const OPTION_HEIGHT: Pixels = px(24.);
pub(super) const CONTROL_GAP: Pixels = px(4.);
const ROW_GAP: Pixels = px(6.);
const GROUP_GAP: Pixels = px(12.);
const MODEL_ICON_WIDTH: Pixels = px(30.);
const MODEL_CHROME_WIDTH: Pixels = px(38.);
const MIN_MODEL_LABEL_WIDTH: Pixels = px(96.);
const MODE_CHROME_WIDTH: Pixels = px(58.);

#[derive(Debug, PartialEq)]
pub(super) struct Fit {
    pub mode_compact: bool,
    pub model_compact: bool,
    pub model_width: Pixels,
}

/// Use the same measured text and fixed chrome as the rendered controls.
pub(super) fn fit(
    available: Pixels,
    mode_label_width: Pixels,
    model_label_width: Pixels,
    trailing_extras_width: Pixels,
) -> Fit {
    let trailing_extras = trailing_extras_width.max(px(0.));
    let fixed = ACTION_SIZE * 4. + CONTROL_GAP * 4. + GROUP_GAP + trailing_extras;
    let natural_model_width = model_label_width.ceil() + MODEL_CHROME_WIDTH;
    let full_mode_width = mode_label_width.ceil() + MODE_CHROME_WIDTH;
    let mode_compact = fixed + full_mode_width + natural_model_width > available;
    let mode_width = if mode_compact {
        ACTION_SIZE
    } else {
        full_mode_width
    };
    let remaining_for_model = (available - fixed - mode_width).max(px(0.));
    let (model_compact, model_width) = if natural_model_width <= remaining_for_model {
        (false, natural_model_width)
    } else if remaining_for_model >= MIN_MODEL_LABEL_WIDTH {
        (false, remaining_for_model)
    } else {
        (true, MODEL_ICON_WIDTH)
    };
    Fit {
        mode_compact,
        model_compact,
        model_width,
    }
}

impl Fit {
    /// Space left after the fitted controls, for optional metadata that must
    /// never change the toolbar's compact state.
    pub fn remaining_width(
        &self,
        available: Pixels,
        mode_label_width: Pixels,
        trailing_extras_width: Pixels,
    ) -> Pixels {
        let fixed =
            ACTION_SIZE * 4. + CONTROL_GAP * 4. + GROUP_GAP + trailing_extras_width.max(px(0.));
        let mode_width = if self.mode_compact {
            ACTION_SIZE
        } else {
            mode_label_width.ceil() + MODE_CHROME_WIDTH
        };
        (available - fixed - mode_width - self.model_width).max(px(0.))
    }
}

pub(super) fn container() -> Div {
    div().w_full().min_w_0().v_flex().gap(ROW_GAP)
}

pub(super) fn options_row() -> Div {
    div()
        .w_full()
        .min_w_0()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(CONTROL_GAP)
}

pub(super) fn row() -> Div {
    div()
        .w_full()
        .min_w_0()
        .h_flex()
        .items_center()
        .gap(GROUP_GAP)
}

pub(super) fn leading() -> Div {
    div()
        .h_flex()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .items_center()
}

pub(super) fn leading_content() -> Div {
    div()
        .h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(CONTROL_GAP)
}

pub(super) fn trailing() -> Div {
    div()
        .h_flex()
        .flex_shrink_0()
        .items_center()
        .justify_end()
        .gap(CONTROL_GAP)
}

pub(super) fn button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .small()
        .h(ACTION_SIZE)
        .px(px(8.))
        .border_1()
        .border_color(rgba(0x00000000))
        .rounded(px(8.))
        .font_normal()
        .line_height(relative(1.5))
}

pub(super) fn option_button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .xsmall()
        .h(OPTION_HEIGHT)
        .px(px(7.))
        .border_1()
        .border_color(rgba(0x00000000))
        .rounded(px(7.))
        .font_normal()
        .flex_shrink_0()
}

pub(super) fn icon_button(id: impl Into<ElementId>, icon: Glyph) -> Button {
    button(id)
        .w(ACTION_SIZE)
        .p_0()
        .flex_shrink_0()
        .child(Icon::new(icon).size(px(16.)).flex_shrink_0())
}

pub(super) fn mode_content(
    label: &'static str,
    compact: bool,
    font_size: Pixels,
    colors: &ThemeColors,
) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap(CONTROL_GAP)
        .text_size(font_size)
        .line_height(relative(1.5))
        .font_normal()
        .whitespace_nowrap()
        .text_color(rgba(colors.foreground_subtle))
        .child(Icon::new(Glyph::Hand).size(px(16.)).flex_shrink_0())
        .when(!compact, |content| {
            content.child(label).child(
                Icon::new(Glyph::ChevronDown)
                    .size(px(14.))
                    .flex_shrink_0()
                    .text_color(rgba(colors.foreground_subtlest)),
            )
        })
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn model_content(
    label: String,
    compact: bool,
    font_size: Pixels,
    colors: &ThemeColors,
) -> Div {
    div()
        .h_flex()
        .min_w_0()
        .items_center()
        .gap(CONTROL_GAP)
        .text_size(font_size)
        .line_height(relative(1.5))
        .font_normal()
        .whitespace_nowrap()
        .text_color(rgba(colors.foreground_subtle))
        .when(compact, |content| {
            content.child(Icon::new(Glyph::Package).size(px(16.)).flex_shrink_0())
        })
        .when(!compact, |content| {
            content
                .child(div().min_w_0().truncate().child(label))
                .child(
                    Icon::new(Glyph::ChevronDown)
                        .size(px(14.))
                        .flex_shrink_0()
                        .text_color(rgba(colors.foreground_subtlest)),
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{AlignItems, FlexDirection, FlexWrap, Overflow};

    #[test]
    fn controls_keep_fixed_geometry_when_interface_rem_changes() {
        let mut label_button = button("mode");
        let mut icon = icon_button("send", Glyph::ArrowUp);
        let mut option = option_button("plan");
        for rem in 12..=20 {
            let rem = px(rem as f32);
            for control in [&mut label_button, &mut icon] {
                let style = control.style();
                assert_eq!(style.size.height, Some(ACTION_SIZE.into()));
                assert_eq!(style.border_widths.left, Some(px(1.).into()));
                assert_eq!(style.text.line_height, Some(relative(1.5)));
            }
            assert_eq!(
                label_button
                    .style()
                    .padding
                    .left
                    .unwrap()
                    .to_pixels(px(480.).into(), rem),
                px(8.)
            );
            assert_eq!(icon.style().size.width, Some(ACTION_SIZE.into()));
            assert_eq!(icon.style().padding.left, Some(px(0.).into()));
            assert_eq!(icon.style().flex_shrink, Some(0.));
            let option_style = option.style();
            assert_eq!(option_style.size.height, Some(OPTION_HEIGHT.into()));
            assert_eq!(option_style.border_widths.left, Some(px(1.).into()));
            assert_eq!(option_style.flex_shrink, Some(0.));
            assert_eq!(
                option_style
                    .padding
                    .left
                    .unwrap()
                    .to_pixels(px(480.).into(), rem),
                px(7.)
            );
        }
    }

    #[test]
    fn toolbar_reserves_trailing_actions_and_prevents_leading_overflow() {
        let mut outer = container();
        let outer_style = outer.style();
        assert_eq!(outer_style.flex_direction, Some(FlexDirection::Column));
        assert_eq!(outer_style.min_size.width, Some(px(0.).into()));
        assert_eq!(outer_style.gap.height, Some(ROW_GAP.into()));

        let mut opts = options_row();
        let opts_style = opts.style();
        assert_eq!(opts_style.flex_direction, Some(FlexDirection::Row));
        assert_eq!(opts_style.flex_wrap, Some(FlexWrap::Wrap));
        assert_eq!(opts_style.min_size.width, Some(px(0.).into()));
        assert_eq!(opts_style.gap.width, Some(CONTROL_GAP.into()));

        let mut row = row();
        let style = row.style();
        assert_eq!(style.flex_direction, Some(FlexDirection::Row));
        assert_eq!(style.align_items, Some(AlignItems::Center));
        assert_eq!(style.min_size.width, Some(px(0.).into()));
        assert_eq!(style.gap.width, Some(GROUP_GAP.into()));

        let mut leading = leading();
        let leading_style = leading.style();
        assert_eq!(leading_style.flex_grow, Some(1.));
        assert_eq!(leading_style.min_size.width, Some(px(0.).into()));
        assert_eq!(leading_style.overflow.x, Some(Overflow::Hidden));
        assert_eq!(leading_style.overflow.y, Some(Overflow::Hidden));

        for mut group in [leading_content(), trailing()] {
            assert_eq!(group.style().flex_shrink, Some(0.));
            assert_eq!(group.style().gap.width, Some(CONTROL_GAP.into()));
        }
    }

    #[test]
    fn labels_follow_interface_size_in_both_themes_and_compact_states() {
        for colors in [ThemeColors::light(), ThemeColors::dark()] {
            for size in 12..=20 {
                for compact in [false, true] {
                    for mut content in [
                        mode_content("Confirm before edit", compact, px(size as f32), &colors),
                        model_content("Model".into(), compact, px(size as f32), &colors),
                    ] {
                        let style = content.style();
                        assert_eq!(style.text.font_size, Some(px(size as f32).into()));
                        assert_eq!(style.text.line_height, Some(relative(1.5)));
                        assert_eq!(style.gap.width, Some(CONTROL_GAP.into()));
                    }
                }
            }
        }
    }

    #[test]
    fn fitting_collapses_mode_then_truncates_model_before_icon_fallback() {
        // fixed chrome=140 (4 action buttons + 4 gaps + group gap), full mode=158, natural model=138: exactly 436px.
        let check = |width| fit(px(width), px(100.), px(100.), px(0.));
        assert_eq!(
            check(436.),
            Fit {
                mode_compact: false,
                model_compact: false,
                model_width: px(138.),
            }
        );
        // Dropping 1px collapses mode first while keeping full model width.
        assert_eq!(
            check(435.),
            Fit {
                mode_compact: true,
                model_compact: false,
                model_width: px(138.),
            }
        );
        // Tightening below natural model width truncates smoothly down to MIN_MODEL_LABEL_WIDTH.
        assert_eq!(
            check(306.),
            Fit {
                mode_compact: true,
                model_compact: false,
                model_width: px(138.),
            }
        );
        assert_eq!(
            check(305.),
            Fit {
                mode_compact: true,
                model_compact: false,
                model_width: px(137.),
            }
        );
        assert_eq!(
            check(264.),
            Fit {
                mode_compact: true,
                model_compact: false,
                model_width: px(96.),
            }
        );
        // Below MIN_MODEL_LABEL_WIDTH, falls back to the compact icon.
        assert_eq!(
            check(263.),
            Fit {
                mode_compact: true,
                model_compact: true,
                model_width: MODEL_ICON_WIDTH,
            }
        );
        // Expanding restores full labels without sticky state.
        assert!(!check(436.).mode_compact);
        assert!(!check(436.).model_compact);
    }

    #[test]
    fn optional_metadata_uses_leftover_space_without_compacting_controls() {
        let available = px(490.);
        let fitted = fit(available, px(100.), px(100.), px(0.));
        assert!(!fitted.mode_compact);
        assert!(!fitted.model_compact);
        assert_eq!(fitted.remaining_width(available, px(100.), px(0.)), px(54.));
    }

    #[test]
    fn draft_composer_shows_full_sensenova_model_without_overlap() {
        // Draft composer 672px - 26px shell chrome = 646px available.
        let available = px(646.);
        let mode_w = px(70.);
        let model_w = px(172.);
        for trailing_extras in [px(0.), px(80.)] {
            let fitted = fit(available, mode_w, model_w, trailing_extras);
            assert_eq!(
                fitted,
                Fit {
                    mode_compact: false,
                    model_compact: false,
                    model_width: px(210.),
                }
            );
            let occupied = ACTION_SIZE * 4.
                + CONTROL_GAP * 4.
                + GROUP_GAP
                + trailing_extras
                + (mode_w + MODE_CHROME_WIDTH)
                + fitted.model_width;
            assert!(occupied <= available);
        }
    }

    #[test]
    fn trailing_extras_participate_in_fitting_without_overflow() {
        for trailing_extras in [px(0.), px(80.), px(180.)] {
            for mode_w in [px(70.), px(140.)] {
                for model_w in [px(100.), px(300.), px(500.)] {
                    let min_valid = ACTION_SIZE * 4.
                        + CONTROL_GAP * 4.
                        + GROUP_GAP
                        + trailing_extras
                        + ACTION_SIZE
                        + MODEL_ICON_WIDTH;
                    for extra_space in [px(0.), px(40.), px(120.), px(300.), px(600.)] {
                        let available = min_valid + extra_space;
                        let fitted = fit(available, mode_w, model_w, trailing_extras);
                        let occupied = ACTION_SIZE * 4.
                            + CONTROL_GAP * 4.
                            + GROUP_GAP
                            + trailing_extras
                            + if fitted.mode_compact {
                                ACTION_SIZE
                            } else {
                                mode_w.ceil() + MODE_CHROME_WIDTH
                            }
                            + fitted.model_width;
                        assert!(
                            occupied <= available,
                            "occupied {:?} exceeded available {:?} (extras {:?}, mode {:?}, model {:?})",
                            occupied,
                            available,
                            trailing_extras,
                            mode_w,
                            model_w
                        );
                    }
                }
            }
        }
    }
}
