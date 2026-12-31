//! Pure-GPUI visual verification diff card and vector image annotation toolbar.

use super::*;
use base64::Engine as _;

impl PiDesktopApp {
    fn image_annotation_pixels_at(
        &self,
        position: gpui::Point<gpui::Pixels>,
    ) -> Option<(u32, u32)> {
        let bounds = {
            let guard = self.dev_tools.file_annotation_bounds.lock().ok()?;
            (*guard)?
        };
        let bw = f32::from(bounds.size.width).max(1.0);
        let bh = f32::from(bounds.size.height).max(1.0);
        let src_w = self
            .dev_tools
            .file_preview_image_meta
            .as_ref()
            .and_then(|m| m.width)
            .map(|w| w as f32)
            .filter(|w| *w > 0.0)
            .unwrap_or(bw);
        let src_h = self
            .dev_tools
            .file_preview_image_meta
            .as_ref()
            .and_then(|m| m.height)
            .map(|h| h as f32)
            .filter(|h| *h > 0.0)
            .unwrap_or(bh);
        // `object_fit: Contain` letterboxes the image inside the tracked wrapper;
        // compute the displayed image rect and map the pointer into source pixels.
        let scale = (bw / src_w).min(bh / src_h);
        let disp_w = (src_w * scale).max(1.0);
        let disp_h = (src_h * scale).max(1.0);
        let off_x = (bw - disp_w) * 0.5;
        let off_y = (bh - disp_h) * 0.5;
        let lx = (f32::from(position.x) - f32::from(bounds.origin.x) - off_x).clamp(0.0, disp_w);
        let ly = (f32::from(position.y) - f32::from(bounds.origin.y) - off_y).clamp(0.0, disp_h);
        let px = ((lx / disp_w) * src_w)
            .round()
            .clamp(0.0, (src_w - 1.0).max(0.0)) as u32;
        let py = ((ly / disp_h) * src_h)
            .round()
            .clamp(0.0, (src_h - 1.0).max(0.0)) as u32;
        Some((px, py))
    }

    pub(crate) fn handle_image_annotation_mouse_down(
        &mut self,
        ev: &gpui::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.dev_tools.file_annotation_tool.is_none() {
            return;
        }
        if let Some((x, y)) = self.image_annotation_pixels_at(ev.position) {
            self.dev_tools.file_annotation_drag_start = Some((x as f32, y as f32));
            cx.notify();
        }
    }

    pub(crate) fn handle_image_annotation_mouse_up(
        &mut self,
        ev: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shape) = self.dev_tools.file_annotation_tool else {
            return;
        };
        let Some((x1, y1)) = self.image_annotation_pixels_at(ev.position) else {
            self.dev_tools.file_annotation_drag_start = None;
            return;
        };
        let (x0, y0) = self
            .dev_tools
            .file_annotation_drag_start
            .take()
            .map(|(x, y)| (x as u32, y as u32))
            .unwrap_or((x1, y1));
        let (x0, y0, x1, y1) = match shape {
            cnx_runtime::visual_verify::AnnotationShapeKind::CalloutPin => (x1, y1, x1, y1),
            cnx_runtime::visual_verify::AnnotationShapeKind::Rect
            | cnx_runtime::visual_verify::AnnotationShapeKind::Arrow => {
                if x0.abs_diff(x1) < 3 && y0.abs_diff(y1) < 3 {
                    let dx = x0.saturating_add(24);
                    let dy = y0.saturating_add(24);
                    (x0, y0, dx, dy)
                } else {
                    (x0, y0, x1, y1)
                }
            }
        };
        let rel_path = self
            .ws_ops
            .selected_preview_file
            .clone()
            .or_else(|| {
                self.dev_tools
                    .file_preview_image_meta
                    .as_ref()
                    .map(|m| m.rel_path.clone())
            })
            .unwrap_or_default();
        if rel_path.is_empty() {
            return;
        }
        self.send_annotated_preview_image_to_chat(&rel_path, shape, x0, y0, x1, y1, window, cx);
        self.dev_tools.file_annotation_tool = None;
        cx.notify();
    }

    pub(crate) fn send_annotated_preview_image_to_chat(
        &mut self,
        rel_path: &str,
        shape: cnx_runtime::visual_verify::AnnotationShapeKind,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let abs = self.active_workspace_dir().join(rel_path);
        let Ok(raw) = std::fs::read(&abs) else {
            self.status_message = self
                .tr(
                    "无法读取预览图片进行圈选批注",
                    "Unable to read preview image for annotation",
                )
                .into();
            cx.notify();
            return;
        };
        let sample_ann = cnx_runtime::visual_verify::ImageVectorAnnotation {
            kind: shape,
            x0,
            y0,
            x1,
            y1,
            color_rgb: 0xef4444,
            label: Some(rel_path.to_string()),
        };
        match cnx_runtime::visual_verify::render_annotated_image_bytes(&raw, &[sample_ann]) {
            Ok(png_bytes) => {
                let attachment = cnx_runtime::ImageAttachment {
                    mime_type: "image/png".into(),
                    data_base64: base64::engine::general_purpose::STANDARD.encode(&png_bytes),
                    width: None,
                    height: None,
                };
                self.draft_state
                    .draft_images
                    .entry(self.session.id.clone())
                    .or_default()
                    .push(attachment);
                let token = format!("@{rel_path} [annotated] ");
                self.prefill_composer_draft(token, window, cx);
                self.status_message = self
                    .tr(
                        "已将带矢量批注的预览图挂载至当前输入框",
                        "Attached vector-annotated preview image to composer",
                    )
                    .into();
                self.notify_composer(cx);
            }
            Err(err) => {
                self.status_message = format!("Annotation failed: {err:#}");
                cx.notify();
            }
        }
    }

    pub(crate) fn render_image_annotation_toolbar(
        &self,
        rel_path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Suppress engineering visual-diff annotation toolbar in Office & Research mode.
        if self.preferences.workbench_mode == cnx_runtime::WorkbenchMode::OfficeResearch {
            return div().into_any_element();
        }
        let colors = self.colors(cx);
        let selected = self.dev_tools.file_annotation_tool;
        div()
            .px_2p5()
            .py_0p5()
            .border_b_1()
            .border_color(colors.border_subtle)
            .h_flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(colors.text_muted)
                    .child(self.tr("批注：", "Annotate:")),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_0p5()
                    .child(
                        Button::new("img-ann-rect-btn")
                            .ghost()
                            .xsmall()
                            .selected(
                                selected
                                    == Some(cnx_runtime::visual_verify::AnnotationShapeKind::Rect),
                            )
                            .tooltip(self.tr(
                                "选择矩形工具后在图片上拖拽框选",
                                "Select Rect, then drag on the image",
                            ))
                            .child(self.tr("矩形", "Rect"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dev_tools.file_annotation_tool =
                                    Some(cnx_runtime::visual_verify::AnnotationShapeKind::Rect);
                                this.dev_tools.file_annotation_drag_start = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("img-ann-arrow-btn")
                            .ghost()
                            .xsmall()
                            .selected(
                                selected
                                    == Some(cnx_runtime::visual_verify::AnnotationShapeKind::Arrow),
                            )
                            .tooltip(self.tr(
                                "选择箭头工具后在图片上从起点拖拽到终点",
                                "Select Arrow, then drag from start to end",
                            ))
                            .child(self.tr("箭头", "Arrow"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dev_tools.file_annotation_tool =
                                    Some(cnx_runtime::visual_verify::AnnotationShapeKind::Arrow);
                                this.dev_tools.file_annotation_drag_start = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("img-ann-pin-btn")
                            .ghost()
                            .xsmall()
                            .selected(
                                selected
                                    == Some(
                                        cnx_runtime::visual_verify::AnnotationShapeKind::CalloutPin,
                                    ),
                            )
                            .tooltip(self.tr(
                                "选择标记工具后在图片上点击目标位置",
                                "Select Pin, then click the target position",
                            ))
                            .child(self.tr("标记", "Pin"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dev_tools.file_annotation_tool = Some(
                                    cnx_runtime::visual_verify::AnnotationShapeKind::CalloutPin,
                                );
                                this.dev_tools.file_annotation_drag_start = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }
}
