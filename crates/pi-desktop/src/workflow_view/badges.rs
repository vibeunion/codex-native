use super::*;

pub(crate) fn stage_marker(status: Status, c: &ThemeColors, reduced_motion: bool) -> AnyElement {
    let color = match status {
        Status::Running => c.workflow_active,
        Status::Completed => c.accent_green,
        Status::Failed => c.workflow_error,
        Status::Waiting | Status::Interrupted => c.workflow_connector,
    };
    let hollow = matches!(status, Status::Waiting | Status::Interrupted);
    div()
        .w(px(16.))
        .h(px(16.))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(if status == Status::Failed { 14. } else { 16. }))
                .h(px(if status == Status::Failed { 14. } else { 16. }))
                .rounded_full()
                .h_flex()
                .items_center()
                .justify_center()
                .child({
                    let dot = div()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded_full()
                        .when(hollow, |dot| dot.border(px(1.5)).border_color(rgb(color)))
                        .when(!hollow, |dot| dot.bg(rgb(color)))
                        .when(status == Status::Running, |dot| {
                            dot.shadow(vec![BoxShadow::new(
                                px(0.),
                                px(0.),
                                rgba((color << 8) | 0x33).into(),
                            )
                            .spread_radius(px(3.))])
                        })
                        .when(status == Status::Failed, |dot| {
                            dot.shadow(vec![BoxShadow::new(
                                px(0.),
                                px(0.),
                                rgba((color << 8) | 0x4d).into(),
                            )
                            .spread_radius(px(2.))])
                        });
                    if status == Status::Running && !reduced_motion {
                        dot.with_animation(
                            "workflow-stage-running",
                            Animation::new(std::time::Duration::from_millis(1600)).repeat(),
                            move |dot, progress| {
                                // Match the reference's 0/12/40 percent beat landmarks.
                                // The enclosing 16px slot stays fixed to avoid moving labels.
                                let scale = if progress < 0.12 {
                                    1.0 + 0.12 * gpui::ease_in_out(progress / 0.12)
                                } else if progress < 0.4 {
                                    1.12 - 0.12 * gpui::ease_in_out((progress - 0.12) / 0.28)
                                } else {
                                    1.0
                                };
                                let wave = (progress / 0.7).min(1.0);
                                let alpha = (0.35 * (1.0 - wave) * 255.0).round() as u32;
                                dot.w(px(10.0 * scale)).h(px(10.0 * scale)).shadow(vec![
                                    BoxShadow::new(
                                        px(0.),
                                        px(0.),
                                        rgba((color << 8) | 0x33).into(),
                                    )
                                    .spread_radius(px(3.)),
                                    BoxShadow::new(
                                        px(0.),
                                        px(0.),
                                        rgba((color << 8) | alpha).into(),
                                    )
                                    .spread_radius(px(3.0 + 5.0 * wave)),
                                ])
                            },
                        )
                        .into_any_element()
                    } else {
                        dot.into_any_element()
                    }
                }),
        )
        .into_any_element()
}

pub(crate) fn role_badge(node: &Node, c: &ThemeColors, reduced_motion: bool) -> AnyElement {
    let badge = div()
        .w(px(20.))
        .h(px(20.))
        .rounded(px(7.))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .justify_center()
        .gap(px(3.));
    if node.kind == NodeKind::Script {
        return badge
            .w(px(16.))
            .h(px(16.))
            .child(
                Icon::new(Glyph::Terminal)
                    .size(px(16.))
                    .text_color(rgba(c.foreground_subtle)),
            )
            .into_any_element();
    }
    // native desktop uses an executor-provided avatar index when available and falls back
    // to the role name hash for legacy snapshots.
    let color = c.workflow_avatars[avatar_slot(node.avatar_index, &node.label)];
    let status = node.status;
    let face = face_canvas(status, 0.0);
    let face = if !reduced_motion
        && matches!(
            status,
            Status::Waiting | Status::Running | Status::Completed | Status::Failed
        ) {
        let animation = Animation::new(std::time::Duration::from_millis(match status {
            Status::Running => 4640,
            Status::Completed => 8530,
            Status::Failed => 8000,
            _ => 2400,
        }));
        let animation = animation.repeat();
        face.with_animation(
            format!("workflow-face-{}-{status:?}", node.id),
            animation,
            move |_, progress| face_canvas(status, progress),
        )
        .into_any_element()
    } else {
        face.into_any_element()
    };
    badge.bg(rgb(color)).child(face).into_any_element()
}

fn face_canvas(status: Status, progress: f32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            // The reference face is a 20-unit tile. Motion is deliberately
            // bounded to eye-level so the badge never changes its layout box.
            let cycle_ms = match status {
                Status::Completed => 8530.,
                Status::Failed => 8000.,
                _ => 4640.,
            };
            let time = progress * cycle_ms;
            let scanning_phase = time % 2320.;
            let leftward = time < 2320.;
            let ease = gpui_kit::base::animation::cubic_bezier(0.42, 0., 0.58, 1.);
            // CSS keyframes interpolate each segment independently.
            let keyed = |t: f32, frames: &[(f32, f32)], smooth: bool| {
                frames
                    .windows(2)
                    .find_map(|pair| {
                        let [(start, from), (end, to)] = pair else {
                            unreachable!()
                        };
                        (t >= *start && t <= *end).then(|| {
                            let fraction = (t - start) / (end - start);
                            from + (to - from) * if smooth { ease(fraction) } else { fraction }
                        })
                    })
                    .unwrap_or(0.)
            };
            let failed_time = time % 4000.;
            let shake = status == Status::Failed
                && time >= 4000.
                && (2280.0..2550.0).contains(&failed_time);
            let terminal_y = match status {
                Status::Completed if (1500.0..1980.0).contains(&time) => keyed(
                    ((time - 1500.) % 240.) / 240.,
                    &[(0., 0.), (0.35, -1.), (0.7, 0.7), (1., 0.)],
                    true,
                ),
                Status::Failed if (1500.0..2100.0).contains(&failed_time) => keyed(
                    (failed_time - 1500.) / 600.,
                    &[(0., 0.), (0.3, -0.5), (0.7, 0.5), (1., 0.)],
                    true,
                ),
                Status::Failed if shake => keyed(
                    ((failed_time - 2280.) % 90.) / 90.,
                    &[(0., 0.), (0.25, -0.35), (0.75, 0.35), (1., 0.)],
                    false,
                ),
                _ => 0.,
            };
            let glance = if status == Status::Running {
                let travel = ease(((scanning_phase - 1960.) / 360.).clamp(0., 1.));
                if leftward {
                    -4. * travel
                } else {
                    -4. * (1. - travel)
                }
            } else if shake {
                keyed(
                    ((failed_time - 2280.) % 90.) / 90.,
                    &[(0., 0.), (0.25, -0.9), (0.75, 0.9), (1., 0.)],
                    false,
                )
            } else {
                0.
            };
            let blink_phase = if status == Status::Completed {
                (time - 2230.) / 300.
            } else {
                (scanning_phase - 1500.) / 230.
            };
            let mut blink = if matches!(status, Status::Running | Status::Completed)
                && (0.0..if status == Status::Completed {
                    1.0
                } else {
                    2.0
                })
                    .contains(&blink_phase)
            {
                let beat = blink_phase.fract();
                if beat < 0.35 {
                    ease(beat / 0.35)
                } else if beat < 0.7 {
                    1. - ease((beat - 0.35) / 0.35)
                } else {
                    0.
                }
            } else {
                0.
            };
            let focused = status == Status::Failed
                && time >= 4000.
                && (2180.0..3380.0).contains(&failed_time);
            if status == Status::Failed && time >= 4000. {
                for start in [2100., 3300.] {
                    let morph = (failed_time - start) / 180.;
                    if (0.0..1.0).contains(&morph) {
                        blink = keyed(morph, &[(0., 0.), (0.4, 1.), (0.5, 1.), (1., 0.)], true);
                    }
                }
            }
            let pill = status == Status::Completed && (1980.0..2530.0).contains(&time);
            let p = |x: f32, y: f32| {
                let y = if status == Status::Failed {
                    9. + (y - 9.) * (1. - blink * 2. / 3.)
                } else {
                    y
                };
                bounds.origin + point(px(x + glance), px(y + terminal_y))
            };
            let mut eyes = gpui::PathBuilder::fill();
            if matches!(status, Status::Waiting | Status::Interrupted) {
                for (index, x) in [5., 10., 15.].into_iter().enumerate() {
                    let wave = (progress * 2400. - 1500. - index as f32 * 200.) / 500.;
                    let offset = if status == Status::Waiting && (0.0..1.0).contains(&wave) {
                        -1.5 * if wave < 0.5 {
                            ease(wave * 2.)
                        } else {
                            1. - ease((wave - 0.5) * 2.)
                        }
                    } else {
                        0.
                    };
                    let y = 10. + offset;
                    eyes.move_to(p(x - 1.5, y));
                    eyes.arc_to(point(px(1.5), px(1.5)), px(0.), false, true, p(x + 1.5, y));
                    eyes.arc_to(point(px(1.5), px(1.5)), px(0.), false, true, p(x - 1.5, y));
                    eyes.close();
                }
            } else {
                for (index, x) in [7., 13.].into_iter().enumerate() {
                    let radius = point(px(2.), px(2.));
                    match status {
                        Status::Completed if !pill => {
                            eyes.move_to(p(x, 11.));
                            eyes.line_to(p(x, 8.));
                            eyes.arc_to(radius, px(0.), false, true, p(x + 4., 8.));
                            eyes.line_to(p(x + 4., 11.));
                        }
                        Status::Failed => {
                            let (left, right) = if (index == 0) != focused {
                                (8., 6.)
                            } else {
                                (6., 8.)
                            };
                            let dy = if focused { 0. } else { 0.3 };
                            eyes.move_to(p(x, left + dy));
                            eyes.line_to(p(x + 4., right + dy));
                            eyes.line_to(p(x + 4., 10. + dy));
                            eyes.arc_to(
                                point(px(2.), px(2. * (1. - blink * 2. / 3.))),
                                px(0.),
                                false,
                                true,
                                p(x, 10. + dy),
                            );
                        }
                        _ => {
                            let scale = 1. - blink * (2. / 3.);
                            let top = 9. - 3. * scale;
                            let radius = point(px(2.), px(2. * scale));
                            eyes.move_to(p(x, top + 2. * scale));
                            eyes.arc_to(radius, px(0.), false, true, p(x + 4., top + 2. * scale));
                            eyes.line_to(p(x + 4., top + 4. * scale));
                            eyes.arc_to(radius, px(0.), false, true, p(x, top + 4. * scale));
                        }
                    }
                    eyes.close();
                }
            }
            if let Ok(path) = eyes.build() {
                window.paint_path(path, rgba((0xffffff << 8) | ((1. - blink) * 255.) as u32));
            }
            if blink > 0. {
                let p = |x: f32, y: f32| bounds.origin + point(px(x + glance), px(y + terminal_y));
                let mut closed = gpui::PathBuilder::fill();
                for x in [7., 13.] {
                    closed.move_to(p(x + 1., 8.));
                    closed.line_to(p(x + 3., 8.));
                    closed.arc_to(point(px(1.), px(1.)), px(0.), false, true, p(x + 3., 10.));
                    closed.line_to(p(x + 1., 10.));
                    closed.arc_to(point(px(1.), px(1.)), px(0.), false, true, p(x + 1., 8.));
                    closed.close();
                }
                if let Ok(path) = closed.build() {
                    window.paint_path(path, rgba((0xffffff << 8) | (blink * 255.) as u32));
                }
            }
        },
    )
    .w(px(20.))
    .h(px(20.))
}

pub(super) fn avatar_slot(index: Option<i32>, name: &str) -> usize {
    match index {
        Some(index) => index.rem_euclid(9) as usize,
        None => {
            name.chars()
                .fold(0u32, |hash, ch| (hash * 31 + ch as u32) % 360) as usize
                % 9
        }
    }
}

pub(super) fn node_status_mark(
    status: Status,
    reduced_motion: bool,
    c: &ThemeColors,
) -> AnyElement {
    let icon = Icon::new(match status {
        Status::Running => Glyph::LoaderCircle,
        Status::Completed => Glyph::CircleCheck,
        Status::Failed => Glyph::CircleX,
        Status::Interrupted => Glyph::Square,
        Status::Waiting => Glyph::Circle,
    })
    .size(px(14.))
    .flex_shrink_0()
    .text_color(if status == Status::Failed {
        rgb(c.workflow_error)
    } else {
        rgba(c.foreground_subtle)
    });
    if status == Status::Running && !reduced_motion {
        icon.with_animation(
            "workflow-node-running",
            Animation::new(std::time::Duration::from_secs(1)).repeat(),
            |icon, progress| icon.rotate(gpui::radians(progress * std::f32::consts::TAU)),
        )
        .into_any_element()
    } else {
        icon.into_any_element()
    }
}

pub(crate) fn status_color(status: Status, c: &ThemeColors) -> Rgba {
    match status {
        Status::Completed => rgb(c.accent_green),
        Status::Running => rgb(c.workflow_active),
        Status::Failed => rgb(c.workflow_error),
        Status::Waiting | Status::Interrupted => rgba(c.foreground_subtlest),
    }
}

pub(crate) fn tally_item(
    status: Status,
    count: usize,
    c: &ThemeColors,
    language: Language,
) -> AnyElement {
    let label = format!(
        "{} {}",
        count,
        status_label(status, language == Language::Chinese)
    );
    div()
        .id(format!("tally-{status:?}"))
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .gap(px(3.))
        .text_size(px(10.))
        .text_color(status_color(status, c))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .child(
            Icon::new(match status {
                Status::Completed => Glyph::CircleCheck,
                Status::Running => Glyph::LoaderCircle,
                Status::Failed => Glyph::CircleX,
                Status::Waiting => Glyph::Circle,
                Status::Interrupted => Glyph::Square,
            })
            .size(px(10.)),
        )
        .child(div().font_medium().child(count.to_string()))
        .into_any_element()
}

pub(crate) fn roster_tally(
    stage: &Stage,
    indexes: &[usize],
    c: &ThemeColors,
    language: Language,
) -> AnyElement {
    div()
        .h_flex()
        .items_center()
        .gap(px(10.))
        .children(
            [
                Status::Completed,
                Status::Running,
                Status::Failed,
                Status::Waiting,
                Status::Interrupted,
            ]
            .into_iter()
            .filter_map(|status| {
                let count = indexes
                    .iter()
                    .filter(|&&i| stage.nodes[i].status == status)
                    .count();
                (count > 0).then(|| tally_item(status, count, c, language))
            }),
        )
        .into_any_element()
}
