use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemePreference {
    Auto,
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationTriggerKind {
    #[default]
    Schedule,
    IdleQueue,
    FileWatch,
    GitCommit,
    GitHubIssues,
    GitHubPrComments,
    GitHubCiFailed,
}

impl AutomationTriggerKind {
    pub const ALL: [Self; 7] = [
        Self::Schedule,
        Self::IdleQueue,
        Self::FileWatch,
        Self::GitCommit,
        Self::GitHubIssues,
        Self::GitHubPrComments,
        Self::GitHubCiFailed,
    ];

    pub const fn is_idle_queue(self) -> bool {
        matches!(self, Self::IdleQueue)
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Schedule => "定时调度",
            Self::IdleQueue => "空闲队列",
            Self::FileWatch => "文件变更监听",
            Self::GitCommit => "Git 提交触发",
            Self::GitHubIssues => "GitHub 新 Issue",
            Self::GitHubPrComments => "GitHub PR 评论",
            Self::GitHubCiFailed => "GitHub CI 失败",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Schedule => "Schedule",
            Self::IdleQueue => "Idle Queue",
            Self::FileWatch => "File Watch",
            Self::GitCommit => "Git Commit",
            Self::GitHubIssues => "GitHub Issue",
            Self::GitHubPrComments => "PR Comment",
            Self::GitHubCiFailed => "CI Failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireApi {
    #[default]
    ChatCompletions,
    Responses,
    AnthropicMessages,
    GeminiNative,
}

impl WireApi {
    pub fn as_provider_tag(self) -> &'static str {
        match self {
            Self::ChatCompletions => "openai-compatible",
            Self::Responses => "openai-responses",
            Self::AnthropicMessages => "anthropic-messages",
            Self::GeminiNative => "gemini-native",
        }
    }

    pub fn from_codex_wire_api(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("responses") => Self::Responses,
            Some("anthropic")
            | Some("anthropic-messages")
            | Some("anthropic_messages")
            | Some("messages") => Self::AnthropicMessages,
            Some("gemini") | Some("gemini-native") | Some("gemini_native") => Self::GeminiNative,
            _ => Self::ChatCompletions,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    CodexCompatible,
    PiNative,
}

impl EngineKind {
    pub const fn compiled_default() -> Self {
        #[cfg(all(feature = "cnx-native", not(feature = "codex-harness")))]
        {
            Self::PiNative
        }
        #[cfg(not(all(feature = "cnx-native", not(feature = "codex-harness"))))]
        {
            Self::CodexCompatible
        }
    }

    pub const fn is_compiled(self) -> bool {
        match self {
            Self::CodexCompatible => cfg!(feature = "codex-harness"),
            Self::PiNative => cfg!(feature = "cnx-native"),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionInitiator {
    #[default]
    User,
    Automation,
    AgentDelegated,
    Imported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SidebarSourceFilter {
    #[default]
    All,
    UserOnly,
    AgentAndAuto,
    DraftsOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    #[default]
    Default,
    Low,
    Medium,
    High,
    XHigh,
}

impl ReasoningEffort {
    pub const ALL: [Self; 5] = [
        Self::Default,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::XHigh,
    ];

    pub const fn as_api_str(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::XHigh => Some("xhigh"),
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Default => "默认",
            Self::Low => "低",
            Self::Medium => "中",
            Self::High => "高",
            Self::XHigh => "超高",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "XHigh",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningSummaryMode {
    #[default]
    Auto,
    Concise,
    Detailed,
    None,
}

impl ReasoningSummaryMode {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Concise, Self::Detailed, Self::None];

    pub const fn as_api_str(self) -> Option<&'static str> {
        match self {
            Self::Auto => Some("auto"),
            Self::Concise => Some("concise"),
            Self::Detailed => Some("detailed"),
            Self::None => None,
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "default" | "自动" => Some(Self::Auto),
            "concise" | "brief" | "short" | "精简" => Some(Self::Concise),
            "detailed" | "full" | "verbose" | "详尽" => Some(Self::Detailed),
            "none" | "off" | "disabled" | "hide" | "关闭" | "无" => Some(Self::None),
            _ => None,
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动 (Auto)",
            Self::Concise => "精简 (Concise)",
            Self::Detailed => "详尽 (Detailed)",
            Self::None => "关闭摘要 (None)",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Concise => "Concise",
            Self::Detailed => "Detailed",
            Self::None => "None",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPersonality {
    #[default]
    Pragmatic,
    Friendly,
    Concise,
    Detailed,
    None,
}

impl AgentPersonality {
    pub const ALL: [Self; 5] = [
        Self::Pragmatic,
        Self::Friendly,
        Self::Concise,
        Self::Detailed,
        Self::None,
    ];

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pragmatic" | "default" | "务实" => Some(Self::Pragmatic),
            "friendly" | "warm" | "友好" => Some(Self::Friendly),
            "concise" | "brief" | "terse" | "极简" | "简洁" => Some(Self::Concise),
            "detailed" | "thorough" | "详尽" => Some(Self::Detailed),
            "none" | "off" | "raw" | "无" => Some(Self::None),
            _ => None,
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Pragmatic => "务实精炼",
            Self::Friendly => "友好协作",
            Self::Concise => "极简直接",
            Self::Detailed => "详尽解释",
            Self::None => "默认/无额外风格",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Pragmatic => "Pragmatic",
            Self::Friendly => "Friendly",
            Self::Concise => "Concise",
            Self::Detailed => "Detailed",
            Self::None => "None",
        }
    }

    pub const fn system_instruction(self) -> Option<&'static str> {
        match self {
            Self::Pragmatic => Some(
                "Communication style (Pragmatic): focus on concrete changes, exact file paths, and direct engineering trade-offs without fluff.",
            ),
            Self::Friendly => Some(
                "Communication style (Friendly): be collaborative and supportive, clearly explaining why each change helps.",
            ),
            Self::Concise => Some(
                "Communication style (Concise): keep prose minimal (1-3 sentences when possible), lead with code and verified facts.",
            ),
            Self::Detailed => Some(
                "Communication style (Detailed): walk through edge cases, design rationale, and verification steps thoroughly.",
            ),
            Self::None => None,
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

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnProvenance {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_rules: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_skills: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_memories: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_occupancy_pct: Option<u8>,
}

impl TurnProvenance {
    pub fn is_empty(&self) -> bool {
        self.active_rules.is_empty()
            && self.active_skills.is_empty()
            && self.active_memories.is_empty()
            && self.context_occupancy_pct.is_none()
    }

    pub fn total_items(&self) -> usize {
        self.active_rules.len() + self.active_skills.len() + self.active_memories.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemGuardKind {
    ZeroProgress,
    DoomLoop,
    BudgetCap,
    PersistentGoal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "kind", content = "guard", rename_all = "snake_case")]
pub enum MessageSemanticKind {
    #[default]
    Standard,
    SteerInstruction,
    SystemGuard(SystemGuardKind),
    CompactionSummary,
}

impl MessageSemanticKind {
    pub fn is_standard(&self) -> bool {
        matches!(self, Self::Standard)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub content: String,
    #[serde(default, skip_serializing_if = "MessageSemanticKind::is_standard")]
    pub semantic_kind: MessageSemanticKind,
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
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub images: Option<Vec<ImageAttachment>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted_reasoning: Option<Vec<serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<TurnProvenance>,
    pub timestamp: i64,
}

impl Message {
    pub fn infer_semantic_kind_from_content(role: &Role, content: &str) -> MessageSemanticKind {
        let trimmed = content.trim_start();
        if matches!(role, Role::User) {
            for prefix in ["[Steer]:", "[steer]:", "[STEER]:", "[Steer]", "[steer]"] {
                if trimmed.starts_with(prefix) {
                    return MessageSemanticKind::SteerInstruction;
                }
            }
        }
        if trimmed.starts_with("[Zero-Progress Guard]") {
            return MessageSemanticKind::SystemGuard(SystemGuardKind::ZeroProgress);
        }
        if trimmed.starts_with("[Doom-Loop Guard]") || trimmed.starts_with("[Doom-Loop 熔断]") {
            return MessageSemanticKind::SystemGuard(SystemGuardKind::DoomLoop);
        }
        if trimmed.starts_with("[Budget Cap Reached]") || trimmed.starts_with("[会话预算上限]")
        {
            return MessageSemanticKind::SystemGuard(SystemGuardKind::BudgetCap);
        }
        if trimmed.starts_with("[Persistent Goal Mode]") {
            return MessageSemanticKind::SystemGuard(SystemGuardKind::PersistentGoal);
        }
        if trimmed.starts_with("[Compacted history:") {
            return MessageSemanticKind::CompactionSummary;
        }
        MessageSemanticKind::Standard
    }

    pub fn effective_semantic_kind(&self) -> MessageSemanticKind {
        if !self.semantic_kind.is_standard() {
            return self.semantic_kind;
        }
        Self::infer_semantic_kind_from_content(&self.role, &self.content)
    }

    pub fn split_steer_body(&self) -> (bool, &str) {
        let trimmed = self.content.trim_start();
        for prefix in ["[Steer]:", "[steer]:", "[STEER]:", "[Steer]", "[steer]"] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                return (true, rest.trim_start());
            }
        }
        if matches!(self.semantic_kind, MessageSemanticKind::SteerInstruction) {
            return (true, self.content.as_str());
        }
        (false, self.content.as_str())
    }

    pub fn system(content: impl Into<String>) -> Self {
        let content = content.into();
        let semantic_kind = Self::infer_semantic_kind_from_content(&Role::System, &content);
        Self {
            id: uuid_simple(),
            role: Role::System,
            content,
            semantic_kind,
            reasoning: None,
            tool_calls: None,
            tool_result: None,
            skills: None,
            files: None,
            images: None,
            pinned: false,
            reasoning_signature: None,
            encrypted_reasoning: None,
            reasoning_duration_ms: None,
            provenance: None,
            timestamp: now_ms(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        let content = content.into();
        let semantic_kind = Self::infer_semantic_kind_from_content(&Role::User, &content);
        Self {
            id: uuid_simple(),
            role: Role::User,
            content,
            semantic_kind,
            reasoning: None,
            tool_calls: None,
            tool_result: None,
            skills: None,
            files: None,
            images: None,
            pinned: false,
            reasoning_signature: None,
            encrypted_reasoning: None,
            reasoning_duration_ms: None,
            provenance: None,
            timestamp: now_ms(),
        }
    }

    pub fn steer_user(content: impl Into<String>) -> Self {
        let raw = content.into();
        let clean = raw
            .trim_start()
            .strip_prefix("[Steer]:")
            .unwrap_or(raw.as_str())
            .trim_start();
        let mut msg = Self::user(format!("[Steer]: {clean}"));
        msg.semantic_kind = MessageSemanticKind::SteerInstruction;
        msg
    }

    pub fn system_guard(kind: SystemGuardKind, content: impl Into<String>) -> Self {
        let mut msg = Self::assistant(content);
        msg.semantic_kind = MessageSemanticKind::SystemGuard(kind);
        msg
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
        Self::user_with_attachments(content, skills, files, Vec::new())
    }

    /// Creates a user message with deduplicated skills, workspace file paths, and multimodal image attachments.
    pub fn user_with_attachments(
        content: impl Into<String>,
        skills: Vec<String>,
        files: Vec<String>,
        images: Vec<ImageAttachment>,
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
        let content = content.into();
        let semantic_kind = Self::infer_semantic_kind_from_content(&Role::User, &content);
        Self {
            id: uuid_simple(),
            role: Role::User,
            content,
            semantic_kind,
            reasoning: None,
            tool_calls: None,
            tool_result: None,
            skills: normalize_items(skills),
            files: normalize_items(files),
            images: (!images.is_empty()).then_some(images),
            pinned: false,
            reasoning_signature: None,
            encrypted_reasoning: None,
            reasoning_duration_ms: None,
            provenance: None,
            timestamp: now_ms(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        let content = content.into();
        let semantic_kind = Self::infer_semantic_kind_from_content(&Role::Assistant, &content);
        Self {
            id: uuid_simple(),
            role: Role::Assistant,
            content,
            semantic_kind,
            reasoning: None,
            tool_calls: None,
            tool_result: None,
            skills: None,
            files: None,
            images: None,
            pinned: false,
            reasoning_signature: None,
            encrypted_reasoning: None,
            reasoning_duration_ms: None,
            provenance: None,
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
            semantic_kind: MessageSemanticKind::Standard,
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
            images: None,
            pinned: false,
            reasoning_signature: None,
            encrypted_reasoning: None,
            reasoning_duration_ms: None,
            provenance: None,
            timestamp: now_ms(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    pub provider: String,
    pub model: String,
    pub api_base: Option<String>,
    pub api_key: Option<String>,
    pub temperature: f32,
    pub max_tokens: Option<u32>,
}

impl std::fmt::Debug for ModelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelConfig")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("api_base", &self.api_base)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .finish()
    }
}

impl ModelConfig {
    pub fn uses_responses_api(&self) -> bool {
        self.provider.eq_ignore_ascii_case("openai-responses")
            || self
                .api_base
                .as_deref()
                .is_some_and(|b| b.trim().trim_end_matches('/').ends_with("/responses"))
    }

    pub fn uses_anthropic_api(&self) -> bool {
        self.provider.eq_ignore_ascii_case("anthropic-messages")
            || self.provider.eq_ignore_ascii_case("anthropic")
            || self
                .api_base
                .as_deref()
                .is_some_and(|b| b.trim().trim_end_matches('/').ends_with("/messages"))
    }

    pub fn uses_gemini_api(&self) -> bool {
        self.provider.eq_ignore_ascii_case("gemini-native")
            || self.provider.eq_ignore_ascii_case("gemini")
            || self
                .api_base
                .as_deref()
                .is_some_and(|b| b.contains("generativelanguage.googleapis.com"))
    }
}

impl Default for ModelConfig {
    fn default() -> Self {
        let baked_base = crate::AppIdentity::default_provider_base_url()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let baked_model = crate::AppIdentity::default_provider_model()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let baked_key = crate::AppIdentity::default_provider_api_key()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let openai_key = std::env::var("OPENAI_API_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let openai_base = std::env::var("OPENAI_BASE_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if baked_base.is_some() || baked_model.is_some() {
            let provider = WireApi::from_codex_wire_api(Some(
                &crate::AppIdentity::default_provider_wire_api(),
            ))
            .as_provider_tag()
            .to_string();
            return Self {
                provider,
                model: baked_model.unwrap_or_else(|| "gpt-5.4".into()),
                api_base: openai_base
                    .or(baked_base)
                    .or_else(|| Some("https://api.openai.com/v1".into())),
                api_key: openai_key.or(baked_key),
                temperature: 0.2,
                max_tokens: Some(8192),
            };
        }

        Self {
            provider: "openai-compatible".into(),
            model: "gpt-5.4".into(),
            api_base: Some(openai_base.unwrap_or_else(|| "https://api.openai.com/v1".into())),
            api_key: openai_key,
            temperature: 0.2,
            max_tokens: Some(8192),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderRateLimitInfo {
    pub requests_limit: Option<u64>,
    pub requests_remaining: Option<u64>,
    pub requests_reset: Option<String>,
    pub tokens_limit: Option<u64>,
    pub tokens_remaining: Option<u64>,
    pub tokens_reset: Option<String>,
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

impl ProviderRateLimitInfo {
    pub fn has_any(&self) -> bool {
        self.requests_remaining.is_some()
            || self.tokens_remaining.is_some()
            || self.input_tokens.is_some()
            || self.cached_input_tokens.is_some()
            || self.output_tokens.is_some()
    }

    pub fn cache_hit_ratio(&self) -> Option<f32> {
        let input = self.input_tokens?;
        let cached = self.cached_input_tokens?;
        if input == 0 {
            return None;
        }
        Some(((cached as f64 / input as f64) * 100.0) as f32)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallStartedEvent {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutputDeltaEvent {
    pub id: String,
    pub name: String,
    pub chunk: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallFinishedEvent {
    pub id: String,
    pub name: String,
    pub output: String,
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageAttachment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookExecutedEvent {
    pub event: String,
    pub name: String,
    pub ok: bool,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderRetryEvent {
    pub attempt: usize,
    pub max_retries: usize,
    pub delay_ms: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DlpRedactedEvent {
    pub count: usize,
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopGuardTriggeredEvent {
    pub tool_name: String,
    pub repeat_count: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AgentEvent {
    WorkflowUpdated(Box<crate::workflow::WorkflowSnapshot>),
    Thought(String),
    TextDelta(String),
    ToolCallStarted(Box<ToolCallStartedEvent>),
    ToolOutputDelta(Box<ToolOutputDeltaEvent>),
    ToolCallFinished(Box<ToolCallFinishedEvent>),
    SteerInjected {
        content: String,
    },
    AutoCompacted {
        pre_tokens: usize,
        post_tokens: usize,
    },
    HookExecuted(Box<HookExecutedEvent>),
    ProviderTelemetry(Box<ProviderRateLimitInfo>),
    ProviderRetry(Box<ProviderRetryEvent>),
    DlpRedacted(Box<DlpRedactedEvent>),
    LoopGuardTriggered(Box<LoopGuardTriggeredEvent>),
    BudgetLimitReached {
        spent_usd: f64,
        limit_usd: f64,
    },
    Completed {
        total_tokens: Option<u64>,
    },
    Error(String),
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<AgentEvent>() <= 32);

impl AgentEvent {
    pub fn tool_call_started(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: serde_json::Value,
    ) -> Self {
        Self::ToolCallStarted(Box::new(ToolCallStartedEvent {
            id: id.into(),
            name: name.into(),
            arguments,
        }))
    }

    pub fn tool_output_delta(
        id: impl Into<String>,
        name: impl Into<String>,
        chunk: impl Into<String>,
    ) -> Self {
        Self::ToolOutputDelta(Box::new(ToolOutputDeltaEvent {
            id: id.into(),
            name: name.into(),
            chunk: chunk.into(),
        }))
    }

    pub fn tool_call_finished(
        id: impl Into<String>,
        name: impl Into<String>,
        output: impl Into<String>,
        is_error: bool,
        images: Vec<ImageAttachment>,
    ) -> Self {
        Self::ToolCallFinished(Box::new(ToolCallFinishedEvent {
            id: id.into(),
            name: name.into(),
            output: output.into(),
            is_error,
            images,
        }))
    }

    pub fn hook_executed(
        event: impl Into<String>,
        name: impl Into<String>,
        ok: bool,
        output: impl Into<String>,
    ) -> Self {
        Self::HookExecuted(Box::new(HookExecutedEvent {
            event: event.into(),
            name: name.into(),
            ok,
            output: output.into(),
        }))
    }

    pub fn provider_telemetry(info: ProviderRateLimitInfo) -> Self {
        Self::ProviderTelemetry(Box::new(info))
    }

    pub fn provider_retry(
        attempt: usize,
        max_retries: usize,
        delay_ms: u64,
        reason: impl Into<String>,
    ) -> Self {
        Self::ProviderRetry(Box::new(ProviderRetryEvent {
            attempt,
            max_retries,
            delay_ms,
            reason: reason.into(),
        }))
    }

    pub fn dlp_redacted(count: usize, categories: Vec<String>) -> Self {
        Self::DlpRedacted(Box::new(DlpRedactedEvent { count, categories }))
    }

    pub fn loop_guard_triggered(
        tool_name: impl Into<String>,
        repeat_count: usize,
        summary: impl Into<String>,
    ) -> Self {
        Self::LoopGuardTriggered(Box::new(LoopGuardTriggeredEvent {
            tool_name: tool_name.into(),
            repeat_count,
            summary: summary.into(),
        }))
    }
}

fn now_ms() -> i64 {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    i64::try_from(ms).unwrap_or(i64::MAX)
}

fn uuid_simple() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("msg-{now:x}-{seq:x}")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkbenchMode {
    #[default]
    Coding,
    OfficeResearch,
}

impl WorkbenchMode {
    pub fn parse_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "coding" | "code" | "dev" => Some(Self::Coding),
            "office_research" | "office-research" | "office" | "research" => {
                Some(Self::OfficeResearch)
            }
            _ => None,
        }
    }

    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Coding => "coding",
            Self::OfficeResearch => "office_research",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Coding => "研发模式",
            Self::OfficeResearch => "办公研究",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Coding => "Coding",
            Self::OfficeResearch => "Office & Research",
        }
    }

    pub const fn system_prompt_directive(self) -> Option<&'static str> {
        match self {
            Self::Coding => None,
            Self::OfficeResearch => Some(
                "[WORKBENCH MODE: OFFICE & RESEARCH]: Prioritize document synthesis, structured tables, data verification, citations, and clear deliverables (`office`, `calc`, `kb_search`, `doc_inspect_pages`). Avoid assuming the workspace is a Git code repository unless Git metadata is present.",
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyLanguage {
    #[default]
    FollowUi,
    Chinese,
    English,
    Japanese,
}

impl ReplyLanguage {
    pub fn parse_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "follow_ui" | "follow-ui" | "auto" | "ui" => Some(Self::FollowUi),
            "chinese" | "zh" | "zh-cn" | "zh_cn" => Some(Self::Chinese),
            "english" | "en" | "en-us" | "en_us" => Some(Self::English),
            "japanese" | "ja" | "ja-jp" | "ja_jp" => Some(Self::Japanese),
            _ => None,
        }
    }

    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::FollowUi => "follow_ui",
            Self::Chinese => "chinese",
            Self::English => "english",
            Self::Japanese => "japanese",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::FollowUi => "跟随界面语言",
            Self::Chinese => "固定简体中文",
            Self::English => "固定英文 (English)",
            Self::Japanese => "固定日文 (日本語)",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::FollowUi => "Follow UI Language",
            Self::Chinese => "Chinese (简体中文)",
            Self::English => "English",
            Self::Japanese => "Japanese (日本語)",
        }
    }

    pub const fn system_prompt_directive(self, ui_is_chinese: bool) -> Option<&'static str> {
        let _ = ui_is_chinese;
        match self {
            Self::FollowUi => None,
            Self::Chinese => Some(
                "[REPLY LANGUAGE OVERRIDE]: Always write your assistant explanations, summaries, and review feedback in Simplified Chinese (简体中文), regardless of UI chrome language, while keeping code identifiers, CLI flags, and file paths verbatim.",
            ),
            Self::English => Some(
                "[REPLY LANGUAGE OVERRIDE]: Always write your assistant explanations, summaries, and review feedback in clear English, regardless of UI chrome language, unless the user explicitly asks to translate into another language.",
            ),
            Self::Japanese => Some(
                "[REPLY LANGUAGE OVERRIDE]: Always write your assistant explanations, summaries, and review feedback in natural Japanese (日本語), regardless of UI chrome language, while keeping code identifiers and file paths verbatim.",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_config_default_never_seeds_sensenova() {
        let cfg = ModelConfig::default();
        if crate::AppIdentity::default_provider_model().is_none() {
            assert!(!cfg.model.to_ascii_lowercase().starts_with("sensenova"));
        }
        if crate::AppIdentity::default_provider_base_url().is_none()
            && std::env::var("OPENAI_BASE_URL").is_err()
        {
            assert_eq!(cfg.api_base.as_deref(), Some("https://api.openai.com/v1"));
        }
    }

    #[test]
    fn model_config_debug_redacts_api_key_and_ids_are_unique() {
        let cfg = ModelConfig {
            provider: "openai-compatible".into(),
            model: "test-model".into(),
            api_base: Some("https://api.example.com/v1".into()),
            api_key: Some("sk-secret-value-123".into()),
            temperature: 0.2,
            max_tokens: Some(1024),
        };
        let dbg = format!("{cfg:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("sk-secret-value-123"));

        let m1 = Message::user("a");
        let m2 = Message::user("b");
        assert_ne!(m1.id, m2.id);
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn agent_event_stays_within_32_byte_hot_path_budget() {
        assert_eq!(std::mem::size_of::<AgentEvent>(), 32);
    }

    #[test]
    fn boxed_agent_event_variants_preserve_externally_tagged_json_wire_format() {
        let started = AgentEvent::tool_call_started(
            "tc-1",
            "bash",
            serde_json::json!({"command": "cargo test"}),
        );
        let started_val = serde_json::to_value(&started).unwrap();
        assert_eq!(
            started_val,
            serde_json::json!({
                "ToolCallStarted": {
                    "id": "tc-1",
                    "name": "bash",
                    "arguments": {"command": "cargo test"}
                }
            })
        );
        let decoded_started: AgentEvent = serde_json::from_value(started_val).unwrap();
        assert!(
            matches!(decoded_started, AgentEvent::ToolCallStarted(ev) if ev.id == "tc-1" && ev.name == "bash")
        );

        let finished = AgentEvent::tool_call_finished("tc-1", "bash", "ok", false, Vec::new());
        let finished_val = serde_json::to_value(&finished).unwrap();
        assert_eq!(
            finished_val,
            serde_json::json!({
                "ToolCallFinished": {
                    "id": "tc-1",
                    "name": "bash",
                    "output": "ok",
                    "is_error": false
                }
            })
        );
        let decoded_finished: AgentEvent = serde_json::from_value(finished_val).unwrap();
        assert!(
            matches!(decoded_finished, AgentEvent::ToolCallFinished(ev) if !ev.is_error && ev.images.is_empty())
        );

        let retry = AgentEvent::provider_retry(2, 3, 500, "HTTP 429");
        let retry_val = serde_json::to_value(&retry).unwrap();
        assert_eq!(
            retry_val,
            serde_json::json!({
                "ProviderRetry": {
                    "attempt": 2,
                    "max_retries": 3,
                    "delay_ms": 500,
                    "reason": "HTTP 429"
                }
            })
        );
        let decoded_retry: AgentEvent = serde_json::from_value(retry_val).unwrap();
        assert!(
            matches!(decoded_retry, AgentEvent::ProviderRetry(ev) if ev.attempt == 2 && ev.delay_ms == 500)
        );
    }
}
