use crate::tools::image_utils::{
    process_encoded_image, DEFAULT_JPEG_QUALITY, DEFAULT_MAX_IMAGE_EDGE,
};
use crate::tools::{Tool, ToolExecutionOutput, WorkspacePath};
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use base64::Engine as _;
use cnx_protocol::types::ImageAttachment;
use cnx_providers::proxy::ProxyConfig;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Normalizes an OpenAI-compatible API base URL into the `/images/generations` endpoint.
pub fn build_images_endpoint(api_base: &str) -> String {
    let trimmed = api_base.trim().trim_end_matches('/');
    let stripped = trimmed
        .strip_suffix("/responses")
        .or_else(|| trimmed.strip_suffix("/chat/completions"))
        .or_else(|| trimmed.strip_suffix("/messages"))
        .unwrap_or(trimmed);
    if stripped.ends_with("/v1") {
        format!("{stripped}/images/generations")
    } else if stripped.is_empty() {
        "https://api.openai.com/v1/images/generations".to_string()
    } else {
        format!("{stripped}/v1/images/generations")
    }
}

/// Decodes image bytes from either `data[0].b64_json` or returns a downloadable `url` from `data[0].url`.
pub(crate) fn extract_generated_image_payload(body: &Value) -> Result<GeneratedPayload> {
    let first = body
        .get("data")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| anyhow!("Image API response missing data[0]"))?;

    if let Some(b64) = first
        .get("b64_json")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .context("Failed to decode image b64_json")?;
        return Ok(GeneratedPayload::Bytes(bytes));
    }

    if let Some(url) = first
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return Ok(GeneratedPayload::Url(url.to_string()));
    }

    bail!("Image API response contains neither b64_json nor url");
}

pub(crate) enum GeneratedPayload {
    Bytes(Vec<u8>),
    Url(String),
}

pub struct GenerateImageTool {
    workspace_dir: PathBuf,
    workspace: WorkspacePath,
    api_base: String,
    api_key: String,
    proxy: ProxyConfig,
}

impl GenerateImageTool {
    pub fn new(
        workspace_dir: impl Into<PathBuf>,
        api_base: impl Into<String>,
        api_key: impl Into<String>,
        proxy: ProxyConfig,
    ) -> Self {
        let root = workspace_dir.into();
        Self {
            workspace: WorkspacePath::new(&root),
            workspace_dir: root,
            api_base: api_base.into(),
            api_key: api_key.into(),
            proxy,
        }
    }

    fn default_rel_path() -> String {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        format!(".codex/generated/image_{ms}.png")
    }

    async fn generate_bytes(&self, arguments: &Value) -> Result<(Vec<u8>, String, String, String)> {
        let prompt = arguments
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("Missing non-empty 'prompt' parameter"))?
            .to_string();

        let model = arguments
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("gpt-image-1")
            .to_string();

        let size = arguments
            .get("size")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| matches!(*s, "1024x1024" | "1536x1024" | "1024x1536" | "auto"))
            .unwrap_or("1024x1024")
            .to_string();

        let rel_or_abs = arguments
            .get("output_path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(Self::default_rel_path);

        if self.api_key.trim().is_empty() {
            bail!("No API key configured for image generation");
        }

        let resolved_out = self.workspace.for_write(&rel_or_abs)?;
        let endpoint = build_images_endpoint(&self.api_base);
        let client = self.proxy.build_reqwest_client(90)?;

        let resp = client
            .post(&endpoint)
            .bearer_auth(self.api_key.trim())
            .json(&json!({
                "model": model,
                "prompt": prompt,
                "size": size,
                "n": 1
            }))
            .send()
            .await
            .with_context(|| format!("Failed to reach image endpoint {endpoint}"))?;

        let status = resp.status();
        let raw_text = cnx_providers::proxy::read_response_text_bounded(resp, 32 * 1024 * 1024)
            .await
            .unwrap_or_default();
        if !status.is_success() {
            bail!(
                "Image generation HTTP {} from {}: {}",
                status,
                endpoint,
                raw_text.chars().take(400).collect::<String>()
            );
        }

        let body: Value =
            serde_json::from_str(&raw_text).context("Invalid JSON from image endpoint")?;
        let image_bytes = match extract_generated_image_payload(&body)? {
            GeneratedPayload::Bytes(bytes) => bytes,
            GeneratedPayload::Url(url) => {
                let (_final_url, img_resp) =
                    cnx_providers::proxy::fetch_public_url_guarded(&url, Some(&self.proxy), 60, 15)
                        .await
                        .context("Generated image URL failed guarded HTTP fetch")?;
                let img_resp = img_resp
                    .error_for_status()
                    .context("Generated image download returned error status")?;
                crate::tools::web::read_response_bytes_strict(img_resp, 24 * 1024 * 1024)
                    .await
                    .context("Failed to read downloaded image bytes")?
            }
        };

        if let Some(parent) = resolved_out.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory {}", parent.display()))?;
        }
        std::fs::write(&resolved_out, &image_bytes).with_context(|| {
            format!(
                "Failed to write generated image to {}",
                resolved_out.display()
            )
        })?;

        let rel_display = resolved_out
            .strip_prefix(&self.workspace_dir)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| resolved_out.display().to_string());

        Ok((image_bytes, rel_display, model, size))
    }
}

#[async_trait]
impl Tool for GenerateImageTool {
    fn name(&self) -> &str {
        "generate_image"
    }

    fn description(&self) -> &str {
        "Generate an image (UI mockup, icon, illustration) using the configured OpenAI-compatible /v1/images/generations endpoint, save it inside the workspace, and return an inline image preview."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "Detailed visual description of the image to generate"
                },
                "output_path": {
                    "type": "string",
                    "description": "Optional workspace-relative output path (default .codex/generated/image_<timestamp>.png)"
                },
                "model": {
                    "type": "string",
                    "description": "Image model identifier (default gpt-image-1)"
                },
                "size": {
                    "type": "string",
                    "enum": ["1024x1024", "1536x1024", "1024x1536", "auto"],
                    "description": "Target image dimensions (default 1024x1024)"
                }
            },
            "required": ["prompt"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        Ok(self.execute_rich(arguments).await?.text)
    }

    async fn execute_rich(&self, arguments: Value) -> Result<ToolExecutionOutput> {
        let (bytes, rel_path, model, size) = self.generate_bytes(&arguments).await?;
        let mut images = Vec::new();
        if let Ok(processed) =
            process_encoded_image(&bytes, "jpeg", DEFAULT_MAX_IMAGE_EDGE, DEFAULT_JPEG_QUALITY)
        {
            images.push(ImageAttachment {
                mime_type: processed.mime_type,
                data_base64: base64::engine::general_purpose::STANDARD.encode(&processed.bytes),
                width: Some(processed.width),
                height: Some(processed.height),
            });
        }
        let summary = format!(
            "Generated image saved to `{rel_path}` ({} bytes, model={model}, size={size}).",
            bytes.len()
        );
        Ok(ToolExecutionOutput::with_images(summary, images))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_images_endpoint_from_various_api_bases() {
        assert_eq!(
            build_images_endpoint("https://api.openai.com/v1"),
            "https://api.openai.com/v1/images/generations"
        );
        assert_eq!(
            build_images_endpoint("https://api.openai.com/v1/responses/"),
            "https://api.openai.com/v1/images/generations"
        );
        assert_eq!(
            build_images_endpoint("https://proxy.example.com/openai/chat/completions"),
            "https://proxy.example.com/openai/v1/images/generations"
        );
        assert_eq!(
            build_images_endpoint("https://proxy.example.com"),
            "https://proxy.example.com/v1/images/generations"
        );
    }

    #[test]
    fn extracts_b64_and_url_payloads() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"png-bytes");
        let v = json!({ "data": [{ "b64_json": encoded }] });
        match extract_generated_image_payload(&v).unwrap() {
            GeneratedPayload::Bytes(b) => assert_eq!(b, b"png-bytes"),
            GeneratedPayload::Url(_) => panic!("expected bytes"),
        }

        let u = json!({ "data": [{ "url": "https://example.com/a.png" }] });
        match extract_generated_image_payload(&u).unwrap() {
            GeneratedPayload::Url(url) => assert_eq!(url, "https://example.com/a.png"),
            GeneratedPayload::Bytes(_) => panic!("expected url"),
        }
    }

    #[tokio::test]
    async fn rejects_output_path_escaping_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let tool = GenerateImageTool::new(
            dir.path(),
            "https://api.openai.com/v1",
            "sk-test-dummy",
            ProxyConfig::default(),
        );
        let err = tool
            .execute(json!({
                "prompt": "clean app icon",
                "output_path": "../escape.png"
            }))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("escapes") || err.to_string().contains("unavailable"),
            "unexpected error: {err}"
        );
        assert!(crate::tools::web::validate_public_http_url("http://127.0.0.1/img.png").is_err());
        assert!(
            crate::tools::web::validate_public_http_url("http://169.254.169.254/latest").is_err()
        );
    }
}
