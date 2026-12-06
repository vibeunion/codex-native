use super::*;

impl PiDesktopApp {
    pub(super) fn workflow_timeline(
        &self,
        scope: WorkflowScope<'_>,
        workflow: &WorkflowSnapshot,
        show_nodes: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::workflow_timeline::{fold_stations, ledge_width, timeline_content_width, FADE};
        let key = scope.key(&["viewport", "chat"]);
        let viewport = {
            let mut handles = self.scroll_ui.workflow_scroll.borrow_mut();
            if !handles.contains_key(&key) {
                // Retain all viewports whose workflow still exists. Arbitrary
                // capacity eviction can reset mounted cards in long transcripts.
                let live: Vec<_> = self
                    .task_states
                    .iter()
                    .flat_map(|(session, state)| {
                        state.workflows.iter().map(move |workflow| {
                            WorkflowScope {
                                session,
                                workflow: &workflow.id,
                            }
                            .key(&["viewport"])
                        })
                    })
                    .collect();
                let current = scope.key(&["viewport"]);
                handles.retain(|stored, _| {
                    stored.starts_with(&current)
                        || live.iter().any(|prefix| stored.starts_with(prefix))
                });
            }
            handles.entry(key.clone()).or_default().clone()
        };
        let scroll = viewport.scroll.clone();
        let running_index = workflow
            .stages
            .iter()
            .rposition(|stage| stage.status == Status::Running);
        viewport.reset_drag_if_invalid(
            f32::from(scroll.bounds().size.width),
            f32::from(scroll.max_offset().x),
        );
        viewport.prepare_camera(running_index);
        let width = f32::from(scroll.bounds().size.width);
        let offset = -f32::from(scroll.offset().x);
        let maximum = f32::from(scroll.max_offset().x);
        let fold = fold_stations(
            workflow.stages.len(),
            offset,
            width,
            viewport.camera_keep_index(),
        );
        let entity_id = cx.entity_id();
        let measured_scroll = scroll.clone();
        let wheel_scroll = scroll.clone();
        let wheel_viewport = viewport.clone();
        let camera_viewport = viewport.clone();
        let hover_viewport = viewport.clone();
        let measured_width = width;
        let measured_offset = offset;
        let measured_maximum = maximum;
        let reduced_motion = self.preferences.reduced_motion;
        let scrollbar_now = std::time::Instant::now();
        if let Some(deadline) = viewport.note_offset(offset, scrollbar_now) {
            self.arm_workflow_scrollbar_hold(viewport.clone(), deadline, cx);
        }
        let scrollbar_frame = viewport.presentation(
            offset,
            width,
            width + maximum,
            self.preferences.reduced_motion,
            scrollbar_now,
        );
        let mut pill_ordinal: usize = 0;
        let mut timeline = div()
            .id(scope.key(&["timeline", "chat"]))
            .relative()
            .w_full()
            .min_w_0()
            // 4px outer breathing + the reference's 6px air above the rail.
            .pt(px(10.))
            .pb(px(12.))
            .on_hover(cx.listener(move |_, hovered: &bool, _, cx| {
                hover_viewport.set_hovered(*hovered);
                cx.notify();
            }))
            .child(
                div()
                    .id(key.clone())
                    .w_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&scroll)
                    .on_scroll(
                        cx.listener(move |_, event: &gpui::ScrollEvent, window, cx| {
                            let delta = event.delta.pixel_delta(window.line_height());
                            // A horizontal-only timeline consumes the gesture only when
                            // it currently has horizontal range and the wheel has a
                            // horizontal component. Vertical scrolling belongs to the
                            // transcript, matching overflow-x-auto.
                            let horizontal_range = wheel_scroll.max_offset().x > px(0.);
                            if crate::workflow_timeline::timeline_consumes_wheel(
                                horizontal_range,
                                f32::from(delta.x),
                            ) {
                                wheel_viewport.mark_user_interaction();
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(timeline_content_width(workflow.stages.len())))
                            .h_flex()
                            .items_start()
                            .gap(px(crate::workflow_timeline::PITCH
                                - crate::workflow_timeline::STATION_WIDTH))
                            .children(workflow.stages.iter().enumerate().map(|(index, stage)| {
                                let first_ordinal = pill_ordinal;
                                pill_ordinal =
                                    pill_ordinal.saturating_add(stage.nodes.len().min(6));
                                self.workflow_stage(
                                    scope,
                                    stage,
                                    index + 1 < workflow.stages.len(),
                                    show_nodes,
                                    !fold.left.contains(&index) && !fold.right.contains(&index),
                                    first_ordinal,
                                    c,
                                    cx,
                                )
                            })),
                    ),
            )
            // Scroll bounds are populated during prepaint. A size change needs
            // one further frame to recompute folded stations, including resize.
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        let current_width = f32::from(measured_scroll.bounds().size.width);
                        let current_offset = -f32::from(measured_scroll.offset().x);
                        let current_maximum = f32::from(measured_scroll.max_offset().x);
                        // Use post-layout bounds, including a newly added stage.
                        // Subsequent renders of the same running stage preserve
                        // the user's manual scroll position.
                        camera_viewport.reset_drag_if_invalid(current_width, current_maximum);
                        if let Some((index, target)) =
                            camera_viewport.camera_target(current_width, current_maximum)
                        {
                            camera_viewport.scroll_to_stage(
                                index,
                                target,
                                reduced_motion,
                                std::time::Instant::now(),
                            );
                            cx.notify(entity_id);
                        }
                        if camera_viewport.advance_scroll(
                            current_maximum,
                            reduced_motion,
                            std::time::Instant::now(),
                        ) {
                            cx.notify(entity_id);
                        }
                        if camera_viewport.scroll_is_moving() {
                            window.request_animation_frame();
                        }
                        // GPUI stores these listeners in the next frame and clears
                        // them on frame reuse; registering during paint is required.
                        let pointer_viewport = camera_viewport.clone();
                        window.on_mouse_event(move |_: &gpui::MouseDownEvent, phase, _, _| {
                            if phase.capture() {
                                pointer_viewport.begin_pointer_sequence();
                            }
                        });
                        let touch_viewport = camera_viewport.clone();
                        let touch_entity = entity_id;
                        window.on_mouse_event(move |event: &gpui::TouchDragEvent, phase, _, cx| {
                            if !phase.capture() {
                                return;
                            }
                            let x = f32::from(event.position.x);
                            let y = f32::from(event.position.y);
                            match event.phase {
                                gpui::TouchPhase::Started => {
                                    touch_viewport.begin_pointer_sequence();
                                    if touch_viewport.bar_contains_y(y)
                                        && touch_viewport
                                            .bar_local_x(x)
                                            .is_some_and(|local| touch_viewport.hits_thumb(local))
                                    {
                                        touch_viewport.begin_thumb_drag(x);
                                        cx.notify(touch_entity);
                                    }
                                }
                                gpui::TouchPhase::Moved => {
                                    if touch_viewport.drag_thumb(x) {
                                        cx.notify(touch_entity);
                                    }
                                }
                                gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled => {
                                    if touch_viewport.finish_thumb_drag() {
                                        cx.notify(touch_entity);
                                    }
                                }
                            }
                        });
                        let drag_viewport = camera_viewport.clone();
                        let drag_entity = entity_id;
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                            if !phase.capture() {
                                return;
                            }
                            if event.pressed_button.is_none() {
                                if drag_viewport.finish_thumb_drag() {
                                    cx.notify(drag_entity);
                                }
                                return;
                            }
                            if drag_viewport.drag_thumb(f32::from(event.position.x)) {
                                cx.notify(drag_entity);
                            }
                        });
                        let release_viewport = camera_viewport.clone();
                        let release_entity = entity_id;
                        window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                            if phase.capture() && release_viewport.finish_thumb_drag() {
                                let _ = event;
                                cx.notify(release_entity);
                            }
                        });
                        if (current_width - measured_width).abs() > 0.5
                            || (current_offset - measured_offset).abs() > 0.5
                            || (current_maximum - measured_maximum).abs() > 0.5
                        {
                            cx.notify(entity_id);
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        for (left, indexes) in [(true, &fold.left), (false, &fold.right)] {
            let overflow = if left {
                offset > 0.5
            } else {
                maximum - offset > 0.5
            };
            if !overflow && indexes.is_empty() {
                continue;
            }
            // GPUI has no CSS mask: composite the same card surface over the
            // outer 40px. Ledge masks affect only the 24px rail, not the pills.
            let surface: Hsla = rgb(c.workflow_bg).into();
            let fade = |rail: bool| {
                let extra = if rail && !indexes.is_empty() {
                    ledge_width(indexes.len()) + 8.
                } else {
                    0.
                };
                div()
                    .absolute()
                    .top(px(10.))
                    .when(rail, |d| d.h(px(24.)))
                    .when(!rail, |d| d.top(px(34.)).bottom(px(12.)))
                    .w(px(FADE))
                    .when(left, |d| d.left(px(extra)))
                    .when(!left, |d| d.right(px(extra)))
                    .bg(gpui::linear_gradient(
                        if left { 90. } else { 270. },
                        gpui::linear_color_stop(surface, 0.),
                        gpui::linear_color_stop(surface.alpha(0.), 1.),
                    ))
            };
            timeline = timeline.child(fade(false)).child(fade(true));
            if !indexes.is_empty() {
                timeline = timeline
                    .child(self.workflow_ledge(scope, workflow, indexes, left, &viewport, c, cx));
            }
        }
        if scrollbar_frame.thumb.is_some() {
            timeline =
                timeline.child(self.workflow_scrollbar(scope, &viewport, &scrollbar_frame, c, cx));
        }
        timeline.into_any_element()
    }

    fn arm_workflow_scrollbar_hold(
        &self,
        viewport: crate::workflow_timeline::Viewport,
        deadline: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        if viewport
            .hold_armed()
            .is_some_and(|current| current <= deadline)
        {
            return;
        }
        viewport.arm_hold(deadline);
        let delay = deadline.saturating_duration_since(std::time::Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                let now = std::time::Instant::now();
                viewport.disarm_hold(deadline);
                if let Some(next) = viewport.scrolling_deadline().filter(|next| *next > now) {
                    this.arm_workflow_scrollbar_hold(viewport.clone(), next, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn workflow_scrollbar(
        &self,
        scope: WorkflowScope<'_>,
        viewport: &crate::workflow_timeline::Viewport,
        frame: &crate::workflow_timeline::ScrollbarFrame,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover_viewport = viewport.clone();
        let press_viewport = viewport.clone();
        let paint_viewport = viewport.clone();
        let track = c.settings_border;
        let thumb_color = c.foreground_subtlest;
        let thumb = frame.thumb;
        let thickness = frame.thickness;
        div()
            .id(scope.key(&["timeline-scrollbar"]))
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(thickness))
            .opacity(frame.opacity)
            .cursor_pointer()
            .on_hover(cx.listener(move |_, hovered: &bool, _, cx| {
                if hover_viewport.set_bar_hovered(*hovered) {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let x = f32::from(event.position.x);
                    let Some(local) = press_viewport.bar_local_x(x) else {
                        return;
                    };
                    if press_viewport.hits_thumb(local) {
                        press_viewport.begin_thumb_drag(x);
                    } else {
                        press_viewport.page_from_local(
                            local,
                            this.preferences.reduced_motion,
                            std::time::Instant::now(),
                        );
                    }
                    cx.notify();
                }),
            )
            .on_click(|_: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
            })
            .child(
                gpui::canvas(
                    {
                        let origin_viewport = paint_viewport.clone();
                        move |bounds, _, _| {
                            origin_viewport.set_bar_bounds(
                                f32::from(bounds.origin.x),
                                f32::from(bounds.origin.y),
                                f32::from(bounds.size.height),
                            );
                        }
                    },
                    move |bounds, _, window, _| {
                        let radius = bounds.size.height / 2.;
                        window.paint_quad(gpui::fill(bounds, rgba(track)).corner_radii(radius));
                        if let Some(thumb) = thumb {
                            let thumb_bounds = gpui::Bounds {
                                origin: point(bounds.origin.x + px(thumb.left), bounds.origin.y),
                                size: gpui::size(px(thumb.width.max(1.)), bounds.size.height),
                            };
                            window.paint_quad(
                                gpui::fill(thumb_bounds, rgba(thumb_color)).corner_radii(radius),
                            );
                        }
                        if paint_viewport.motion_is_running() {
                            window.request_animation_frame();
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "GPUI layout composition keeps independent timeline, viewport, theme, and context inputs explicit"
    )]
    fn workflow_ledge(
        &self,
        scope: WorkflowScope<'_>,
        workflow: &WorkflowSnapshot,
        indexes: &[usize],
        left: bool,
        viewport: &crate::workflow_timeline::Viewport,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let more = indexes.len().saturating_sub(3);
        let ledge_width = crate::workflow_timeline::ledge_width(indexes.len());
        let stub_width = crate::workflow_timeline::ledge_stub_width(
            indexes,
            left,
            -f32::from(viewport.scroll.offset().x),
            f32::from(viewport.scroll.bounds().size.width),
        );
        let has_open_stub = if left {
            indexes
                .last()
                .is_some_and(|index| *index + 1 < workflow.stages.len())
        } else {
            indexes.first().is_some_and(|index| *index > 0)
        };
        let keyboard_viewport = viewport.clone();
        let shown = if left {
            &indexes[more..]
        } else {
            &indexes[..indexes.len().min(3)]
        };
        let count = || {
            div()
                .w(px(26.))
                .flex_shrink_0()
                .text_size(px(11.))
                .font_family(cx.theme().mono_font_family.clone())
                .text_center()
                .text_color(rgba(c.foreground_subtlest))
                .child(format!("+{more}"))
        };
        div()
            .id(scope.key(&["ledge-keys", if left { "left" } else { "right" }]))
            .absolute()
            .top(px(10.))
            .h(px(24.))
            .when(left, |d| d.left_0())
            .when(!left, |d| d.right_0())
            .w(px(ledge_width))
            .px(px(8.))
            .h_flex()
            .items_center()
            .bg(rgb(c.workflow_bg))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                let modifiers = &event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform {
                    return;
                }
                let scroll = &keyboard_viewport.scroll;
                if let Some(target) = crate::workflow_timeline::keyboard_stage_offset(
                    &event.keystroke.key,
                    -f32::from(scroll.offset().x),
                    f32::from(scroll.max_offset().x),
                ) {
                    keyboard_viewport.mark_user_interaction();
                    keyboard_viewport.scroll_to(
                        target,
                        this.preferences.reduced_motion,
                        std::time::Instant::now(),
                    );
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .when(left && more > 0, |d| d.child(count()))
            .children(shown.iter().enumerate().map(|(position, &index)| {
                let stage = &workflow.stages[index];
                let handle = viewport.scroll.clone();
                let manual_viewport = viewport.clone();
                let label = format!(
                    "{} · {}",
                    stage.label,
                    status_label(stage.status, self.language == Language::Chinese)
                );
                div()
                    .h_flex()
                    .items_center()
                    .flex_shrink_0()
                    .when(position > 0, |row| {
                        row.child(div().w(px(6.)).h(px(1.)).bg(rgba(c.foreground_subtlest)))
                    })
                    .child(
                        div()
                            // Keep the reference's 10px lamp pitch while
                            // expanding only the interactive area to 18px.
                            .relative()
                            .w(px(10.))
                            .h(px(10.))
                            .child(
                                Button::new(scope.key(&[
                                    "ledge",
                                    if left { "left" } else { "right" },
                                    &stage.id,
                                ]))
                                .ghost()
                                .small()
                                .p_0()
                                .absolute()
                                .left(px(-4.))
                                .top(px(-4.))
                                .w(px(18.))
                                .min_w(px(18.))
                                .h(px(18.))
                                .rounded_full()
                                .accessibility_label(label.clone())
                                .tooltip(label)
                                .child(stage_marker(
                                    stage.status,
                                    c,
                                    self.preferences.reduced_motion,
                                ))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        manual_viewport.mark_user_interaction();
                                        let target = crate::workflow_timeline::camera_left(
                                            index,
                                            f32::from(handle.bounds().size.width),
                                            f32::from(handle.max_offset().x),
                                        );
                                        manual_viewport.scroll_to_stage(
                                            index,
                                            target,
                                            this.preferences.reduced_motion,
                                            std::time::Instant::now(),
                                        );
                                        cx.stop_propagation();
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
            }))
            .when(!left && more > 0, |d| d.child(count()))
            .when(stub_width > 0. && has_open_stub, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(11.5))
                        .h(px(1.))
                        .w(px(stub_width))
                        .when(left, |d| d.left(px(ledge_width - 8.)))
                        .when(!left, |d| d.right(px(ledge_width - 8.)))
                        .bg(rgba(c.foreground_subtlest)),
                )
            })
            .into_any_element()
    }
}
