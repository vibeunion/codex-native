use super::PiAgent;
use crate::types::{ImageAttachment, Message, ModelConfig, Role};
use crate::VisionSupport;

pub(super) fn model_vision_capability(model_config: &ModelConfig) -> VisionSupport {
    crate::model_capabilities::builtin_model_capabilities(&model_config.model).vision
}

impl PiAgent {
    pub(super) fn can_borrow_zero_copy_for_request(&self, messages: &[Message]) -> bool {
        self.extra_middlewares.is_empty()
            && !self.plan_mode
            && !Self::has_expandable_attachments(messages)
            && !self.should_ocr_fallback_for_messages(messages)
            && !crate::compact::needs_historical_image_pruning(
                messages,
                crate::compact::DEFAULT_KEEP_RECENT_IMAGE_MESSAGES,
            )
            && !crate::dlp::messages_need_redaction(messages, &self.dlp_config)
    }

    pub(super) fn messages_have_images(messages: &[Message]) -> bool {
        messages.iter().any(message_has_images)
    }

    pub(super) fn should_ocr_fallback_for_messages(&self, messages: &[Message]) -> bool {
        self.vision_capability.is_unsupported() && Self::messages_have_images(messages)
    }

    /// Replaces image parts on the LLM-only request copy with OS OCR text when the
    /// active model is explicitly text-only. Canonical history keeps the images.
    pub(super) async fn apply_ocr_fallback(&self, llm_messages: &mut [Message]) {
        if !self.vision_capability.is_unsupported() {
            return;
        }
        for msg in llm_messages.iter_mut() {
            let images: Vec<ImageAttachment> = if msg.role == Role::User {
                msg.images.take().unwrap_or_default()
            } else if msg.role == Role::Tool {
                msg.tool_result
                    .as_mut()
                    .map(|receipt| std::mem::take(&mut receipt.images))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            if images.is_empty() {
                continue;
            }
            let ocr_block = render_ocr_blocks(images).await;
            append_ocr_block(&mut msg.content, &ocr_block);
            if let Some(receipt) = msg.tool_result.as_mut() {
                receipt.output = msg.content.clone();
            }
        }
    }
}

fn message_has_images(message: &Message) -> bool {
    message
        .images
        .as_ref()
        .is_some_and(|images| !images.is_empty())
        || message
            .tool_result
            .as_ref()
            .is_some_and(|receipt| !receipt.images.is_empty())
}

async fn render_ocr_blocks(images: Vec<ImageAttachment>) -> String {
    let mut block = String::new();
    for (idx, image) in images.into_iter().enumerate() {
        let result =
            tokio::task::spawn_blocking(move || crate::tools::ocr::ocr_image_attachment(&image))
                .await;
        let section = match result {
            Ok(Ok(output)) if !output.text.trim().is_empty() => format!(
                "[System OCR fallback — image {} via {}]\n{}",
                idx + 1,
                output.backend,
                output.text.trim()
            ),
            Ok(Ok(_)) => format!(
                "[System OCR fallback — image {}: no text detected]",
                idx + 1
            ),
            Ok(Err(error)) => format!(
                "[System OCR fallback unavailable for image {}: {error}]",
                idx + 1
            ),
            Err(error) => format!(
                "[System OCR fallback failed for image {}: {error}]",
                idx + 1
            ),
        };
        block.push_str(&section);
        block.push_str("\n\n");
    }
    block.trim_end().to_string()
}

fn append_ocr_block(content: &mut String, block: &str) {
    if block.trim().is_empty() {
        return;
    }
    if !content.trim().is_empty() {
        if !content.ends_with('\n') {
            content.push('\n');
        }
        content.push('\n');
    }
    content.push_str(block);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ModelConfig, ToolResult};

    fn invalid_attachment() -> ImageAttachment {
        ImageAttachment {
            mime_type: "image/png".into(),
            data_base64: "not-valid-base64".into(),
            width: None,
            height: None,
        }
    }

    #[test]
    fn vision_unsupported_gates_ocr_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let text_only = PiAgent::new(
            dir.path(),
            ModelConfig {
                model: "deepseek-chat".into(),
                ..Default::default()
            },
        );
        assert!(text_only.vision_capability.is_unsupported());
        let msg = Message::user_with_attachments(
            "look",
            Vec::new(),
            Vec::new(),
            vec![invalid_attachment()],
        );
        assert!(text_only.should_ocr_fallback_for_messages(std::slice::from_ref(&msg)));

        let vision = PiAgent::new(
            dir.path(),
            ModelConfig {
                model: "gpt-5.4".into(),
                ..Default::default()
            },
        );
        assert!(vision.vision_capability.is_supported());
        assert!(!vision.should_ocr_fallback_for_messages(&[msg]));
    }

    #[tokio::test]
    async fn ocr_fallback_strips_images_and_appends_error_text() {
        let dir = tempfile::tempdir().unwrap();
        let agent = PiAgent::new(
            dir.path(),
            ModelConfig {
                model: "deepseek-chat".into(),
                ..Default::default()
            },
        );
        let user = Message::user_with_attachments(
            "describe",
            Vec::new(),
            Vec::new(),
            vec![invalid_attachment()],
        );
        let tool = Message::tool_result_with_images(
            "call-1",
            "read_file",
            "Image file",
            vec![invalid_attachment()],
            false,
        );
        let mut messages = vec![user, tool];
        agent.apply_ocr_fallback(&mut messages).await;

        assert!(messages[0].images.is_none());
        assert!(messages[0].content.contains("System OCR fallback"));
        let receipt: &ToolResult = messages[1].tool_result.as_ref().unwrap();
        assert!(receipt.images.is_empty());
        assert!(receipt.output.contains("System OCR fallback"));
        assert!(messages[1].content.contains("System OCR fallback"));
    }
}
