use super::{normalize_base_url, AuthProvider, WireApi};

pub fn wire_api_display_label(wire_api: WireApi) -> &'static str {
    match wire_api {
        WireApi::ChatCompletions => "OpenAI Chat Completions (/chat/completions)",
        WireApi::Responses => "OpenAI Responses (/responses)",
        WireApi::AnthropicMessages => "Anthropic Messages (/v1/messages)",
        WireApi::GeminiNative => "Google Gemini (/models/{model}:streamGenerateContent)",
    }
}

pub fn wire_api_endpoint_preview(base_url: &str, wire_api: WireApi) -> String {
    let base = normalize_base_url(base_url);
    let clean = base.trim_end_matches('/');
    if clean.is_empty() {
        return match wire_api {
            WireApi::ChatCompletions => "/v1/chat/completions".into(),
            WireApi::Responses => "/v1/responses".into(),
            WireApi::AnthropicMessages => "/v1/messages".into(),
            WireApi::GeminiNative => "/v1beta/models/{model}:streamGenerateContent".into(),
        };
    }
    match wire_api {
        WireApi::ChatCompletions => format!("{clean}/chat/completions"),
        WireApi::Responses => format!("{clean}/responses"),
        WireApi::AnthropicMessages => format!("{clean}/messages"),
        WireApi::GeminiNative => format!("{clean}/models/{{model}}:streamGenerateContent"),
    }
}

pub struct ChannelPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub base_url: &'static str,
    pub wire_api: WireApi,
    pub api_key_url: Option<&'static str>,
    pub default_models: &'static [(&'static str, &'static str)],
}

pub const CHANNEL_PRESETS: &[ChannelPreset] = &[
    ChannelPreset {
        id: "openai",
        name: "OpenAI",
        base_url: "https://api.openai.com/v1",
        wire_api: WireApi::Responses,
        api_key_url: Some("https://platform.openai.com/api-keys"),
        default_models: &[
            ("GPT-6.3 Astra", "gpt-6.3-astra"),
            ("GPT-6.2 Sol", "gpt-6.2-sol"),
            ("GPT-6.2 Astra", "gpt-6.2-astra"),
            ("GPT-5.4", "gpt-5.4"),
            ("GPT-5.3 Codex", "gpt-5.3-codex"),
            ("o3", "o3"),
        ],
    },
    ChannelPreset {
        id: "anthropic",
        name: "Anthropic (Claude)",
        base_url: "https://api.anthropic.com/v1",
        wire_api: WireApi::AnthropicMessages,
        api_key_url: Some("https://console.anthropic.com/settings/keys"),
        default_models: &[
            ("Claude Sonnet 4.5", "claude-sonnet-4-5"),
            ("Claude Opus 4.1", "claude-opus-4-1"),
            ("Claude Haiku 4.5", "claude-haiku-4-5"),
        ],
    },
    ChannelPreset {
        id: "gemini",
        name: "Google Gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta",
        wire_api: WireApi::GeminiNative,
        api_key_url: Some("https://aistudio.google.com/apikey"),
        default_models: &[
            ("Gemini 2.5 Pro", "gemini-2.5-pro"),
            ("Gemini 2.5 Flash", "gemini-2.5-flash"),
        ],
    },
    ChannelPreset {
        id: "deepseek",
        name: "DeepSeek",
        base_url: "https://api.deepseek.com/v1",
        wire_api: WireApi::ChatCompletions,
        api_key_url: Some("https://platform.deepseek.com/api_keys"),
        default_models: &[
            ("DeepSeek Chat", "deepseek-chat"),
            ("DeepSeek Reasoner", "deepseek-reasoner"),
        ],
    },
    ChannelPreset {
        id: "openrouter",
        name: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        wire_api: WireApi::ChatCompletions,
        api_key_url: Some("https://openrouter.ai/settings/keys"),
        default_models: &[
            ("Claude Sonnet 4.5", "anthropic/claude-sonnet-4-5"),
            ("GPT-5.4", "openai/gpt-5.4"),
        ],
    },
    ChannelPreset {
        id: "glm",
        name: "GLM Coding Plan",
        base_url: "https://open.bigmodel.cn/api/coding/paas/v4",
        wire_api: WireApi::ChatCompletions,
        api_key_url: Some("https://open.bigmodel.cn/usercenter/proj-mgmt/apikeys"),
        default_models: &[
            ("GLM-5.4", "glm-5.4"),
            ("GLM-5.3", "glm-5.3"),
            ("GLM-5.3 Flash", "glm-5.3-flash"),
        ],
    },
    ChannelPreset {
        id: "kimi",
        name: "Kimi (Moonshot)",
        base_url: "https://api.moonshot.cn/v1",
        wire_api: WireApi::ChatCompletions,
        api_key_url: Some("https://platform.moonshot.cn/console/api-keys"),
        default_models: &[
            ("Kimi K2.5", "kimi-k2.5"),
            ("Kimi K2 Thinking", "kimi-k2-thinking"),
        ],
    },
    ChannelPreset {
        id: "sensenova",
        name: "SenseNova",
        base_url: "https://token.sensenova.cn/v1",
        wire_api: WireApi::ChatCompletions,
        api_key_url: None,
        default_models: &[
            ("SenseNova 6.8 Flash", "sensenova-6.8-flash"),
            ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
        ],
    },
    ChannelPreset {
        id: "azure_openai",
        name: "Azure OpenAI",
        base_url: "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
        wire_api: WireApi::ChatCompletions,
        api_key_url: None,
        default_models: &[("GPT-5.4 (Azure)", "gpt-5.4"), ("o3 (Azure)", "o3")],
    },
    ChannelPreset {
        id: "aws_bedrock",
        name: "AWS Bedrock",
        base_url: "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1",
        wire_api: WireApi::ChatCompletions,
        api_key_url: None,
        default_models: &[
            (
                "Claude Sonnet 4 (Bedrock)",
                "anthropic.claude-sonnet-4-20250514-v1:0",
            ),
            ("DeepSeek R1 (Bedrock)", "deepseek.r1-v1:0"),
        ],
    },
    ChannelPreset {
        id: "ollama",
        name: "Ollama (Local)",
        base_url: "http://localhost:11434/v1",
        wire_api: WireApi::ChatCompletions,
        api_key_url: None,
        default_models: &[("Qwen 2.5 Coder 32B", "qwen2.5-coder:32b")],
    },
];

pub fn default_endpoint_for_provider(provider: AuthProvider) -> (&'static str, WireApi) {
    match provider {
        AuthProvider::ChatGpt => ("https://chatgpt.com/backend-api/codex", WireApi::Responses),
        AuthProvider::DeepSeek => ("https://api.deepseek.com/v1", WireApi::ChatCompletions),
        AuthProvider::Anthropic => ("https://api.anthropic.com/v1", WireApi::AnthropicMessages),
        AuthProvider::Gemini => (
            "https://generativelanguage.googleapis.com/v1beta",
            WireApi::GeminiNative,
        ),
        AuthProvider::AzureOpenAi => (
            "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
            WireApi::ChatCompletions,
        ),
        AuthProvider::AwsBedrock => (
            "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1",
            WireApi::ChatCompletions,
        ),
        AuthProvider::Provider => (
            "https://open.bigmodel.cn/api/coding/paas/v4",
            WireApi::ChatCompletions,
        ),
        AuthProvider::Pi | AuthProvider::Custom => {
            ("https://api.openai.com/v1", WireApi::ChatCompletions)
        }
    }
}

pub fn default_models_for_provider(
    provider: AuthProvider,
) -> &'static [(&'static str, &'static str)] {
    match provider {
        AuthProvider::ChatGpt => &[
            ("GPT-6.3 Astra", "gpt-6.3-astra"),
            ("GPT-6.2 Sol", "gpt-6.2-sol"),
            ("GPT-6.2 Astra", "gpt-6.2-astra"),
            ("GPT-5.4", "gpt-5.4"),
            ("GPT-5.3 Codex", "gpt-5.3-codex"),
            ("GPT-5.2 Codex", "gpt-5.2-codex"),
            ("o3", "o3"),
        ],
        AuthProvider::DeepSeek => &[
            ("DeepSeek Chat", "deepseek-chat"),
            ("DeepSeek Reasoner", "deepseek-reasoner"),
        ],
        AuthProvider::Anthropic => &[
            ("Claude Sonnet 4.5", "claude-sonnet-4-5"),
            ("Claude Opus 4.1", "claude-opus-4-1"),
        ],
        AuthProvider::Gemini => &[
            ("Gemini 2.5 Pro", "gemini-2.5-pro"),
            ("Gemini 2.5 Flash", "gemini-2.5-flash"),
        ],
        AuthProvider::AzureOpenAi => &[("GPT-5.4 (Azure)", "gpt-5.4")],
        AuthProvider::AwsBedrock => &[(
            "Claude Sonnet 4 (Bedrock)",
            "anthropic.claude-sonnet-4-20250514-v1:0",
        )],
        AuthProvider::Provider => &[
            ("GLM-5.4", "glm-5.4"),
            ("GLM-5.3", "glm-5.3"),
            ("GLM-5.3 Flash", "glm-5.3-flash"),
        ],
        AuthProvider::Pi | AuthProvider::Custom => &[("GPT-5.4", "gpt-5.4")],
    }
}
