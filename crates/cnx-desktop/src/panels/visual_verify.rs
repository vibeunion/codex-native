//! Pure-GPUI visual verification diff card and vector image annotation toolbar.

use super::*;
use base64::Engine as _;

impl PiDesktopApp {
    pub(crate) fn send_annotated_preview_image_to_chat(
        &mut self,
        rel_path: &str,
        shape: cnx_runtime::visual_verify::AnnotationShapeKind,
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
            x0: 24,
            y0: 24,
            x1: 180,
            y1: 120,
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
        let r1 = rel_path.to_string();
        let r2 = rel_path.to_string();
        let r3 = rel_path.to_string();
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
                            .tooltip(self.tr(
                                "添加矩形框选并回传至当前对话",
                                "Add rect callout and send to chat",
                            ))
                            .child(self.tr("矩形", "Rect"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.send_annotated_preview_image_to_chat(
                                    &r1,
                                    cnx_runtime::visual_verify::AnnotationShapeKind::Rect,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("img-ann-arrow-btn")
                            .ghost()
                            .xsmall()
                            .tooltip(self.tr(
                                "添加箭头指示并回传至当前对话",
                                "Add arrow callout and send to chat",
                            ))
                            .child(self.tr("箭头", "Arrow"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.send_annotated_preview_image_to_chat(
                                    &r2,
                                    cnx_runtime::visual_verify::AnnotationShapeKind::Arrow,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("img-ann-pin-btn")
                            .ghost()
                            .xsmall()
                            .tooltip(self.tr(
                                "添加标记点并回传至当前对话",
                                "Add pin callout and send to chat",
                            ))
                            .child(self.tr("标记", "Pin"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.send_annotated_preview_image_to_chat(
                                    &r3,
                                    cnx_runtime::visual_verify::AnnotationShapeKind::CalloutPin,
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .into_any_element()
    }
}
