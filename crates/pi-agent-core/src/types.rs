use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    CodexCompatible,
    PiNative,
}

impl EngineKind {
    pub const fn compiled_default() -> Self {
        #[cfg(all(feature = "pi-native", not(feature = "codex-harness")))]
        {
            Self::PiNative
        }
        #[cfg(not(all(feature = "pi-native", not(feature = "codex-harness"))))]
        {
            Self::CodexCompatible
        }
    }

    pub const fn is_compiled(self) -> bool {
        match self {
            Self::CodexCompatible => cfg!(feature = "codex-harness"),
            Self::PiNative => cfg!(feature = "pi-native"),
        }
    }
}

impl Default for EngineKind {
    fn default() -> Self {
        Self::compiled_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionSource {
    Local,
    CodexDesktop,
    CodexHarness,
    Pi,
    Imported,
}

impl Default for SessionSource {
    fn default() -> Self {
        match EngineKind::default() {
            EngineKind::CodexCompatible => Self::CodexHarness,
            EngineKind::PiNative => Self::Pi,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub mime_type: String,
    pub data_base64: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub name: String,
    pub output: String,
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageAttachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reasoning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_result: Option<ToolResult>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub skills: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub files: Option<Vec<String>>,
    pub timestamp: i64,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            id: uuid_simple(),
            role: Role::System,
            content: content.into(),
            reasoning: None,
            tool_calls: None,
            tool_result: None,
            skills: None,
            files: None,
            timestamp: now_ms(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            id: uuid_simple(),
            role: Role::User,
            content: content.into(),
            reasoning: None,
            tool_calls: None,
            tool_result: None,
            skills: None,
            files: None,
            timestamp: now_ms(),
        }
    }

    /// Creates a user message with deduplicated, non-empty attached skill IDs.
    pub fn user_with_skills(content: impl Into<String>, skills: Vec<String>) -> Self {
        Self::user_with_context(content, skills, Vec::new())
    }

    /// Creates a user message with deduplicated, non-empty attached skill IDs and workspace file paths.
    pub fn user_with_context(
        content: impl Into<String>,
        skills: Vec<String>,
        files: Vec<String>,
    ) -> Self {
        fn normalize_items(items: Vec<String>) -> Option<Vec<String>> {
            let mut normalized = Vec::new();
            for item in items {
                let trimmed = item.trim();
                if !trimmed.is_empty() && !normalized.iter().any(|existing| existing == trimmed) {
                    normalized.push(trimmed.to_string());
                }
            }
            (!normalized.is_empty()).then_some(normalized)
        }
        Self {
            id: uuid_simple(),
            role: Role::User,
            content: content.into(),
            reasoning: None,
            tool_calls: None,
            tool_result: None,
            skills: normalize_items(skills),
            files: normalize_items(files),
            timestamp: now_ms(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            id: uuid_simple(),
            role: Role::Assistant,
            content: content.into(),
            reasoning: None,
            tool_calls: None,
            tool_result: None,
            skills: None,
            files: None,
            timestamp: now_ms(),
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        output: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Self::tool_result_with_images(tool_call_id, name, output, Vec::new(), is_error)
    }

    pub fn tool_result_with_images(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        output: impl Into<String>,
        images: Vec<ImageAttachment>,
        is_error: bool,
    ) -> Self {
        let output_str = output.into();
        Self {
            id: uuid_simple(),
            role: Role::Tool,
            content: output_str.clone(),
            reasoning: None,
            tool_calls: None,
            tool_result: Some(ToolResult {
                tool_call_id: tool_call_id.into(),
                name: name.into(),
                output: output_str,
                is_error,
                images,
            }),
            skills: None,
            files: None,
            timestamp: now_ms(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    pub provider: String,
    pub model: String,
    pub api_base: Option<String>,
    pub api_key: Option<String>,
    pub temperature: f32,
    pub max_tokens: Option<u32>,
}

impl Default for ModelConfig {
    fn default() -> Self {
        let api_key = std::env::var("SENSENOVA_API_KEY")
            .or_else(|_| std::env::var("OPENAI_API_KEY"))
            .ok();
        Self {
            provider: "openai-compatible".into(),
            model: "sensenova-6.8-flash-lite".into(),
            api_base: Some("https://token.sensenova.cn/v1".into()),
            api_key,
            temperature: 0.2,
            max_tokens: Some(8192),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AgentEvent {
    WorkflowUpdated(crate::workflow::WorkflowSnapshot),
    Thought(String),
    TextDelta(String),
    ToolCallStarted {
        id: String,
        name: String,
        arguments: serde_json::Value,
    },
    ToolCallFinished {
        id: String,
        name: String,
        output: String,
        is_error: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ImageAttachment>,
    },
    Completed {
        total_tokens: Option<u64>,
    },
    Error(String),
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn uuid_simple() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("msg-{:x}", now)
}
