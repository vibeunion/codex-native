use anyhow::Result;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CACHE_CONTROL};
use serde_json::{json, Value};

fn apply_sse_stream_headers(headers: &mut HeaderMap) {
    headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
}

use cnx_protocol::types::{
    AgentEvent, Message, ModelConfig, ReasoningEffort, ReasoningSummaryMode,
};

use super::anthropic::{
    anthropic_headers, anthropic_request_body, anthropic_request_url, AnthropicStream,
};
use super::gemini::{gemini_headers, gemini_request_body, gemini_request_url, GeminiStream};
use super::responses::{responses_request_body, responses_request_url, ResponsesStream};
use super::stream::ResponseStream;
use super::{append_extra_headers, request_body, request_headers, request_url};

pub struct ChatRequestContext<'a> {
    pub config: &'a ModelConfig,
    pub messages: &'a [Message],
    pub tools: Option<Value>,
    pub reasoning_effort: ReasoningEffort,
    pub reasoning_summary: ReasoningSummaryMode,
    pub web_search_enabled: bool,
    pub prompt_cache_retention: Option<&'a str>,
    pub prompt_cache_key: Option<&'a str>,
    pub service_tier: Option<&'a str>,
    pub output_schema: Option<&'a Value>,
    pub extra_headers: &'a [(String, String)],
}

pub trait WireStreamDecoder: Send {
    fn stream_label(&self) -> &'static str;
    fn push(&mut self, bytes: &[u8]) -> Result<()>;
    fn is_done(&self) -> bool;
    fn take_events(&mut self) -> Vec<AgentEvent>;
    fn finish(self: Box<Self>) -> Result<(Message, Option<u64>)>;
}

pub trait WireProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn request_url(&self, config: &ModelConfig) -> Result<reqwest::Url>;
    fn build_headers(&self, ctx: &ChatRequestContext<'_>) -> Result<HeaderMap>;
    fn build_body(&self, ctx: &ChatRequestContext<'_>) -> Result<Value>;
    fn create_decoder(&self) -> Box<dyn WireStreamDecoder>;
}

impl WireStreamDecoder for ResponseStream {
    fn stream_label(&self) -> &'static str {
        "LLM"
    }

    fn push(&mut self, bytes: &[u8]) -> Result<()> {
        ResponseStream::push(self, bytes)
    }

    fn is_done(&self) -> bool {
        ResponseStream::is_done(self)
    }

    fn take_events(&mut self) -> Vec<AgentEvent> {
        ResponseStream::take_events(self)
    }

    fn finish(self: Box<Self>) -> Result<(Message, Option<u64>)> {
        ResponseStream::finish(*self)
    }
}

impl WireStreamDecoder for ResponsesStream {
    fn stream_label(&self) -> &'static str {
        "LLM"
    }

    fn push(&mut self, bytes: &[u8]) -> Result<()> {
        ResponsesStream::push(self, bytes)
    }

    fn is_done(&self) -> bool {
        ResponsesStream::is_done(self)
    }

    fn take_events(&mut self) -> Vec<AgentEvent> {
        ResponsesStream::take_events(self)
    }

    fn finish(self: Box<Self>) -> Result<(Message, Option<u64>)> {
        ResponsesStream::finish(*self)
    }
}

impl WireStreamDecoder for AnthropicStream {
    fn stream_label(&self) -> &'static str {
        "Anthropic"
    }

    fn push(&mut self, bytes: &[u8]) -> Result<()> {
        AnthropicStream::push(self, bytes)
    }

    fn is_done(&self) -> bool {
        AnthropicStream::is_done(self)
    }

    fn take_events(&mut self) -> Vec<AgentEvent> {
        AnthropicStream::take_events(self)
    }

    fn finish(self: Box<Self>) -> Result<(Message, Option<u64>)> {
        AnthropicStream::finish(*self)
    }
}

impl WireStreamDecoder for GeminiStream {
    fn stream_label(&self) -> &'static str {
        "Gemini"
    }

    fn push(&mut self, bytes: &[u8]) -> Result<()> {
        GeminiStream::push(self, bytes)
    }

    fn is_done(&self) -> bool {
        GeminiStream::is_done(self)
    }

    fn take_events(&mut self) -> Vec<AgentEvent> {
        GeminiStream::take_events(self)
    }

    fn finish(self: Box<Self>) -> Result<(Message, Option<u64>)> {
        GeminiStream::finish(*self)
    }
}

pub fn endpoint_is_amazon_bedrock(api_base: Option<&str>, model_id: &str) -> bool {
    let base_lc = api_base.unwrap_or("").to_ascii_lowercase();
    let model_lc = model_id.to_ascii_lowercase();
    base_lc.contains("amazonaws.com")
        || base_lc.contains("bedrock")
        || model_lc.starts_with("anthropic.")
        || model_lc.starts_with("us.anthropic.")
        || model_lc.starts_with("openai.gpt-")
        || model_lc.contains("bedrock")
}

pub fn endpoint_is_google_vertex(api_base: Option<&str>, model_id: &str) -> bool {
    let base_lc = api_base.unwrap_or("").to_ascii_lowercase();
    let model_lc = model_id.to_ascii_lowercase();
    base_lc.contains("aiplatform.googleapis.com")
        || base_lc.contains("vertexai")
        || model_lc.contains("vertex")
}

/// Bedrock and Vertex AI do not support OpenAI `24h` / `persistent` prompt-cache retention (`#67276`).
pub fn endpoint_supports_persistent_prompt_cache(api_base: Option<&str>, model_id: &str) -> bool {
    !endpoint_is_amazon_bedrock(api_base, model_id)
        && !endpoint_is_google_vertex(api_base, model_id)
}

pub fn endpoint_supports_openai_service_tier(api_base: Option<&str>, model_id: &str) -> bool {
    let base_lc = api_base.unwrap_or("").to_ascii_lowercase();
    !endpoint_is_amazon_bedrock(api_base, model_id)
        && !endpoint_is_google_vertex(api_base, model_id)
        && !base_lc.contains("generativelanguage.googleapis.com")
        && !base_lc.contains("api.anthropic.com")
}

pub struct OpenAiChatWireProvider;
pub struct OpenAiResponsesWireProvider;
pub struct AnthropicWireProvider;
pub struct GeminiWireProvider;

static OPENAI_CHAT_PROVIDER: OpenAiChatWireProvider = OpenAiChatWireProvider;
static OPENAI_RESPONSES_PROVIDER: OpenAiResponsesWireProvider = OpenAiResponsesWireProvider;
static ANTHROPIC_PROVIDER: AnthropicWireProvider = AnthropicWireProvider;
static GEMINI_PROVIDER: GeminiWireProvider = GeminiWireProvider;

impl WireProvider for OpenAiChatWireProvider {
    fn id(&self) -> &'static str {
        "openai-chat"
    }

    fn request_url(&self, config: &ModelConfig) -> Result<reqwest::Url> {
        request_url(config.api_base.as_deref())
    }

    fn build_headers(&self, ctx: &ChatRequestContext<'_>) -> Result<HeaderMap> {
        let mut headers = request_headers(ctx.config.api_key.as_deref())?;
        apply_sse_stream_headers(&mut headers);
        append_extra_headers(&mut headers, ctx.extra_headers)?;
        Ok(headers)
    }

    fn build_body(&self, ctx: &ChatRequestContext<'_>) -> Result<Value> {
        let mut req = request_body(
            ctx.config,
            ctx.messages,
            ctx.tools.clone(),
            ctx.reasoning_effort,
        )?;
        if let Some(tier) = ctx.service_tier.filter(|_| {
            endpoint_supports_openai_service_tier(ctx.config.api_base.as_deref(), &ctx.config.model)
        }) {
            req["service_tier"] = json!(tier);
        }
        if let Some(schema) = ctx.output_schema {
            req["response_format"] = json!({
                "type": "json_schema",
                "json_schema": {
                    "name": "codex_output",
                    "schema": schema,
                }
            });
        }
        Ok(req)
    }

    fn create_decoder(&self) -> Box<dyn WireStreamDecoder> {
        Box::new(ResponseStream::default())
    }
}

impl WireProvider for OpenAiResponsesWireProvider {
    fn id(&self) -> &'static str {
        "openai-responses"
    }

    fn request_url(&self, config: &ModelConfig) -> Result<reqwest::Url> {
        responses_request_url(config.api_base.as_deref())
    }

    fn build_headers(&self, ctx: &ChatRequestContext<'_>) -> Result<HeaderMap> {
        let mut headers = request_headers(ctx.config.api_key.as_deref())?;
        apply_sse_stream_headers(&mut headers);
        append_extra_headers(&mut headers, ctx.extra_headers)?;
        Ok(headers)
    }

    fn build_body(&self, ctx: &ChatRequestContext<'_>) -> Result<Value> {
        let mut req = responses_request_body(
            ctx.config,
            ctx.messages,
            ctx.tools.clone(),
            ctx.reasoning_effort,
            ctx.reasoning_summary,
            ctx.web_search_enabled,
        )?;
        if let Some(retention) = ctx.prompt_cache_retention.filter(|ret| {
            let is_persistent =
                ret.eq_ignore_ascii_case("24h") || ret.eq_ignore_ascii_case("persistent");
            !is_persistent
                || endpoint_supports_persistent_prompt_cache(
                    ctx.config.api_base.as_deref(),
                    &ctx.config.model,
                )
        }) {
            req["prompt_cache_retention"] = json!(retention);
        }
        if let Some(cache_key) = ctx.prompt_cache_key {
            req["prompt_cache_key"] = json!(cache_key);
        }
        if let Some(tier) = ctx.service_tier.filter(|_| {
            endpoint_supports_openai_service_tier(ctx.config.api_base.as_deref(), &ctx.config.model)
        }) {
            req["service_tier"] = json!(tier);
        }
        if let Some(schema) = ctx.output_schema {
            req["text"] = json!({
                "format": {
                    "type": "json_schema",
                    "name": "codex_output",
                    "schema": schema,
                    "strict": false,
                }
            });
        }
        Ok(req)
    }

    fn create_decoder(&self) -> Box<dyn WireStreamDecoder> {
        Box::new(ResponsesStream::default())
    }
}

impl WireProvider for AnthropicWireProvider {
    fn id(&self) -> &'static str {
        "anthropic-messages"
    }

    fn request_url(&self, config: &ModelConfig) -> Result<reqwest::Url> {
        anthropic_request_url(config.api_base.as_deref())
    }

    fn build_headers(&self, ctx: &ChatRequestContext<'_>) -> Result<HeaderMap> {
        let mut headers = anthropic_headers(
            ctx.config.api_key.as_deref(),
            ctx.prompt_cache_retention.is_some(),
        )?;
        apply_sse_stream_headers(&mut headers);
        append_extra_headers(&mut headers, ctx.extra_headers)?;
        Ok(headers)
    }

    fn build_body(&self, ctx: &ChatRequestContext<'_>) -> Result<Value> {
        anthropic_request_body(
            ctx.config,
            ctx.messages,
            ctx.tools.clone(),
            ctx.reasoning_effort,
            ctx.prompt_cache_retention.is_some(),
        )
    }

    fn create_decoder(&self) -> Box<dyn WireStreamDecoder> {
        Box::new(AnthropicStream::default())
    }
}

impl WireProvider for GeminiWireProvider {
    fn id(&self) -> &'static str {
        "gemini-native"
    }

    fn request_url(&self, config: &ModelConfig) -> Result<reqwest::Url> {
        gemini_request_url(config.api_base.as_deref(), &config.model)
    }

    fn build_headers(&self, ctx: &ChatRequestContext<'_>) -> Result<HeaderMap> {
        let mut headers = gemini_headers(ctx.config.api_key.as_deref())?;
        apply_sse_stream_headers(&mut headers);
        append_extra_headers(&mut headers, ctx.extra_headers)?;
        Ok(headers)
    }

    fn build_body(&self, ctx: &ChatRequestContext<'_>) -> Result<Value> {
        let mut req = gemini_request_body(
            ctx.config,
            ctx.messages,
            ctx.tools.clone(),
            ctx.reasoning_effort,
        )?;
        if let Some(schema) = ctx.output_schema {
            if let Some(gen_cfg) = req
                .get_mut("generationConfig")
                .and_then(|v| v.as_object_mut())
            {
                gen_cfg.insert("responseMimeType".to_string(), json!("application/json"));
                gen_cfg.insert("responseSchema".to_string(), schema.clone());
            }
        }
        Ok(req)
    }

    fn create_decoder(&self) -> Box<dyn WireStreamDecoder> {
        Box::new(GeminiStream::default())
    }
}

pub fn resolve_wire_provider(config: &ModelConfig) -> &'static dyn WireProvider {
    if config.uses_anthropic_api() {
        &ANTHROPIC_PROVIDER
    } else if config.uses_gemini_api() {
        &GEMINI_PROVIDER
    } else if config.uses_responses_api() {
        &OPENAI_RESPONSES_PROVIDER
    } else {
        &OPENAI_CHAT_PROVIDER
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::types::Message;

    fn ctx_for<'a>(
        config: &'a ModelConfig,
        messages: &'a [Message],
        schema: Option<&'a Value>,
    ) -> ChatRequestContext<'a> {
        ChatRequestContext {
            config,
            messages,
            tools: None,
            reasoning_effort: ReasoningEffort::Medium,
            reasoning_summary: ReasoningSummaryMode::Auto,
            web_search_enabled: true,
            prompt_cache_retention: Some("24h"),
            prompt_cache_key: Some("cache-key-1"),
            service_tier: Some("flex"),
            output_schema: schema,
            extra_headers: &[],
        }
    }

    #[test]
    fn resolves_all_four_wire_providers_with_expected_precedence() {
        let chat = ModelConfig::default();
        assert_eq!(resolve_wire_provider(&chat).id(), "openai-chat");

        let resp = ModelConfig {
            provider: "openai-responses".into(),
            ..Default::default()
        };
        assert_eq!(resolve_wire_provider(&resp).id(), "openai-responses");

        let anth = ModelConfig {
            provider: "anthropic-messages".into(),
            ..Default::default()
        };
        assert_eq!(resolve_wire_provider(&anth).id(), "anthropic-messages");

        let gem = ModelConfig {
            provider: "gemini-native".into(),
            ..Default::default()
        };
        assert_eq!(resolve_wire_provider(&gem).id(), "gemini-native");
    }

    #[test]
    fn builds_protocol_specific_bodies_urls_and_headers() {
        let msgs = [Message::user("hello")];
        let schema = json!({"type": "object", "properties": {"ok": {"type": "boolean"}}});

        let chat_cfg = ModelConfig {
            api_base: Some("https://api.example.com/v1".into()),
            api_key: Some("sk-test".into()),
            ..Default::default()
        };
        let chat_p = resolve_wire_provider(&chat_cfg);
        let chat_ctx = ctx_for(&chat_cfg, &msgs, Some(&schema));
        assert_eq!(
            chat_p.request_url(&chat_cfg).unwrap().as_str(),
            "https://api.example.com/v1/chat/completions"
        );
        let chat_body = chat_p.build_body(&chat_ctx).unwrap();
        assert_eq!(chat_body["service_tier"], "flex");
        assert_eq!(chat_body["response_format"]["type"], "json_schema");
        assert!(chat_p
            .build_headers(&chat_ctx)
            .unwrap()
            .contains_key("authorization"));

        let resp_cfg = ModelConfig {
            provider: "openai-responses".into(),
            api_base: Some("https://api.example.com/v1".into()),
            api_key: Some("sk-test".into()),
            ..Default::default()
        };
        let resp_p = resolve_wire_provider(&resp_cfg);
        let resp_ctx = ctx_for(&resp_cfg, &msgs, Some(&schema));
        assert_eq!(
            resp_p.request_url(&resp_cfg).unwrap().as_str(),
            "https://api.example.com/v1/responses"
        );
        let resp_body = resp_p.build_body(&resp_ctx).unwrap();
        assert_eq!(resp_body["prompt_cache_retention"], "24h");
        assert_eq!(resp_body["prompt_cache_key"], "cache-key-1");
        assert_eq!(resp_body["service_tier"], "flex");
        assert_eq!(resp_body["text"]["format"]["type"], "json_schema");

        let anth_cfg = ModelConfig {
            provider: "anthropic".into(),
            model: "claude-3-7-sonnet-20250219".into(),
            api_base: Some("https://api.anthropic.com/v1".into()),
            api_key: Some("sk-ant".into()),
            ..Default::default()
        };
        let anth_p = resolve_wire_provider(&anth_cfg);
        let anth_ctx = ctx_for(&anth_cfg, &msgs, None);
        assert_eq!(
            anth_p.request_url(&anth_cfg).unwrap().as_str(),
            "https://api.anthropic.com/v1/messages"
        );
        let anth_hdr = anth_p.build_headers(&anth_ctx).unwrap();
        assert!(anth_hdr.contains_key("x-api-key"));
        assert!(anth_hdr.contains_key("anthropic-beta"));

        let gem_cfg = ModelConfig {
            provider: "gemini".into(),
            model: "gemini-2.5-pro".into(),
            api_base: Some("https://generativelanguage.googleapis.com/v1beta".into()),
            api_key: Some("gk-test".into()),
            ..Default::default()
        };
        let gem_p = resolve_wire_provider(&gem_cfg);
        let gem_ctx = ctx_for(&gem_cfg, &msgs, Some(&schema));
        assert!(gem_p
            .request_url(&gem_cfg)
            .unwrap()
            .as_str()
            .contains("models/gemini-2.5-pro:streamGenerateContent?alt=sse"));
        let gem_body = gem_p.build_body(&gem_ctx).unwrap();
        assert_eq!(
            gem_body["generationConfig"]["responseMimeType"],
            "application/json"
        );
        assert!(gem_p
            .build_headers(&gem_ctx)
            .unwrap()
            .contains_key("x-goog-api-key"));

        let bedrock_cfg = ModelConfig {
            provider: "openai-compatible".into(),
            model: "anthropic.claude-sonnet-4-20250514-v1:0".into(),
            api_base: Some("https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1".into()),
            api_key: Some("ak-test".into()),
            ..Default::default()
        };
        let bedrock_p = resolve_wire_provider(&bedrock_cfg);
        let mut bedrock_ctx = ctx_for(&bedrock_cfg, &msgs, None);
        bedrock_ctx.service_tier = Some("ultrafast");
        let bedrock_body = bedrock_p.build_body(&bedrock_ctx).unwrap();
        assert!(bedrock_body.get("service_tier").is_none());

        let mut ultra_ctx = ctx_for(&resp_cfg, &msgs, None);
        ultra_ctx.service_tier = Some("ultrafast");
        let ultra_body = resp_p.build_body(&ultra_ctx).unwrap();
        assert_eq!(ultra_body["service_tier"], "ultrafast");
    }
}
