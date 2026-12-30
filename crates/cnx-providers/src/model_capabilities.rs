use crate::codex_config::CodexModelCatalogEntry;
use cnx_protocol::types::ReasoningEffort;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisionSupport {
    Supported,
    Unsupported,
    #[default]
    Unknown,
}

impl VisionSupport {
    pub const fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }

    pub const fn is_unsupported(self) -> bool {
        matches!(self, Self::Unsupported)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelCapabilities {
    pub vision: VisionSupport,
    pub supported_reasoning_efforts: Vec<ReasoningEffort>,
    pub default_reasoning_effort: Option<ReasoningEffort>,
    pub supports_tools: bool,
    pub context_window: Option<usize>,
    pub max_output_tokens: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelMetadataLayer {
    pub manual_vision: Option<bool>,
    pub detected_vision: Option<bool>,
    pub manual_context_window: Option<usize>,
    pub detected_context_window: Option<usize>,
    pub manual_max_output_tokens: Option<usize>,
    pub detected_max_output_tokens: Option<usize>,
}

pub fn format_token_count_badge(tokens: usize) -> String {
    if tokens == 0 {
        return String::new();
    }
    if tokens >= 1_000_000 {
        if tokens.is_multiple_of(1_048_576) {
            return format!("{}M", tokens / 1_048_576);
        }
        if tokens.is_multiple_of(1_000_000) {
            return format!("{}M", tokens / 1_000_000);
        }
        return format!("{:.1}M", tokens as f64 / 1_000_000.0);
    }
    if tokens >= 1_000 {
        let k = if tokens.is_multiple_of(1_024) && !tokens.is_multiple_of(1_000) {
            tokens / 1_024
        } else {
            tokens / 1_000
        };
        return format!("{k}K");
    }
    tokens.to_string()
}

impl ModelCapabilities {
    pub fn supports_reasoning(&self) -> bool {
        !self.supported_reasoning_efforts.is_empty()
    }

    pub fn clamp_effort(&self, requested: ReasoningEffort) -> ReasoningEffort {
        if !self.supports_reasoning() {
            return ReasoningEffort::Default;
        }
        if requested == ReasoningEffort::Default {
            return self
                .default_reasoning_effort
                .unwrap_or(ReasoningEffort::Default);
        }
        if self.supported_reasoning_efforts.contains(&requested) {
            return requested;
        }
        let target_rank = effort_rank(requested);
        let default_rank = self.default_reasoning_effort.map(effort_rank);
        self.supported_reasoning_efforts
            .iter()
            .copied()
            .min_by_key(|cand| {
                let rank = effort_rank(*cand);
                let dist = rank.abs_diff(target_rank);
                let dist_to_default = default_rank.map_or(0, |d| rank.abs_diff(d));
                (dist, dist_to_default, rank)
            })
            .unwrap_or(ReasoningEffort::Default)
    }

    pub fn effective_display_effort(&self, current: ReasoningEffort) -> ReasoningEffort {
        self.clamp_effort(current)
    }
}

const fn effort_rank(effort: ReasoningEffort) -> u8 {
    match effort {
        ReasoningEffort::Default => 0,
        ReasoningEffort::Low => 1,
        ReasoningEffort::Medium => 2,
        ReasoningEffort::High => 3,
        ReasoningEffort::XHigh => 4,
    }
}

pub fn parse_reasoning_effort_token(raw: &str) -> Option<ReasoningEffort> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" | "minimal" | "min" => Some(ReasoningEffort::Low),
        "medium" | "med" => Some(ReasoningEffort::Medium),
        "high" => Some(ReasoningEffort::High),
        "xhigh" | "extra_high" | "extra-high" | "max" => Some(ReasoningEffort::XHigh),
        "default" | "auto" => Some(ReasoningEffort::Default),
        _ => None,
    }
}

fn normalize_model_name(model_id: &str) -> String {
    let mut s = model_id.trim().to_ascii_lowercase();
    for prefix in [
        "openrouter/",
        "openai/",
        "anthropic/",
        "google/",
        "deepseek/",
        "x-ai/",
        "moonshotai/",
        "z-ai/",
        "qwen/",
        "meta-llama/",
        "mistralai/",
        "models/",
    ] {
        if let Some(stripped) = s.strip_prefix(prefix) {
            s = stripped.to_string();
        }
    }
    if let Some((base, _variant)) = s.split_once(':') {
        if !base.is_empty() && !base.contains('/') {
            return base.to_string();
        }
    }
    s
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn caps(
    vision: VisionSupport,
    efforts: &[ReasoningEffort],
    default_effort: Option<ReasoningEffort>,
    context_window: Option<usize>,
    max_output_tokens: Option<usize>,
) -> ModelCapabilities {
    ModelCapabilities {
        vision,
        supported_reasoning_efforts: efforts.to_vec(),
        default_reasoning_effort: default_effort,
        supports_tools: true,
        context_window,
        max_output_tokens,
    }
}

pub fn builtin_model_capabilities(model_id: &str) -> ModelCapabilities {
    let id = normalize_model_name(model_id);
    if id.is_empty() {
        return ModelCapabilities {
            vision: VisionSupport::Unknown,
            supported_reasoning_efforts: Vec::new(),
            default_reasoning_effort: None,
            supports_tools: true,
            context_window: None,
            max_output_tokens: None,
        };
    }

    const L_M_H: &[ReasoningEffort] = &[
        ReasoningEffort::Low,
        ReasoningEffort::Medium,
        ReasoningEffort::High,
    ];
    const L_H_XH: &[ReasoningEffort] = &[
        ReasoningEffort::Low,
        ReasoningEffort::High,
        ReasoningEffort::XHigh,
    ];
    const L_M_H_XH: &[ReasoningEffort] = &[
        ReasoningEffort::Low,
        ReasoningEffort::Medium,
        ReasoningEffort::High,
        ReasoningEffort::XHigh,
    ];

    // OpenAI GPT-6 / GPT-5 / Codex family
    if contains_any(
        &id,
        &[
            "gpt-6.3-astra",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6",
            "gpt-5.4",
            "gpt-5.3-codex",
            "gpt-5.2-codex",
            "gpt-5.2",
            "gpt-5.1-codex-max",
        ],
    ) {
        let default = if contains_any(&id, &["-max", "-pro"]) {
            ReasoningEffort::High
        } else {
            ReasoningEffort::Medium
        };
        return caps(
            VisionSupport::Supported,
            L_M_H_XH,
            Some(default),
            Some(400_000),
            Some(128_000),
        );
    }
    if contains_any(
        &id,
        &[
            "gpt-5.1-codex",
            "gpt-5.1",
            "gpt-5-mini",
            "gpt-5-nano",
            "gpt-5",
            "codex-mini",
        ],
    ) {
        return caps(
            VisionSupport::Supported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(400_000),
            Some(128_000),
        );
    }

    // OpenAI o-series
    if contains_any(&id, &["o1-mini", "o3-mini"]) {
        return caps(
            VisionSupport::Unsupported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(200_000),
            Some(100_000),
        );
    }
    if id == "o1"
        || id.starts_with("o1-")
        || id == "o3"
        || id.starts_with("o3-")
        || id.starts_with("o4-mini")
    {
        return caps(
            VisionSupport::Supported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(200_000),
            Some(100_000),
        );
    }

    // OpenAI GPT-4 / 3.5
    if contains_any(
        &id,
        &[
            "gpt-4o",
            "gpt-4.1",
            "gpt-4-turbo",
            "gpt-4-vision",
            "chatgpt-4o",
        ],
    ) {
        let ctx = if id.contains("gpt-4.1") {
            1_047_576
        } else {
            128_000
        };
        let out = if id.contains("gpt-4.1") {
            32_768
        } else {
            16_384
        };
        return caps(VisionSupport::Supported, &[], None, Some(ctx), Some(out));
    }
    if id == "gpt-4" || id.starts_with("gpt-4-") || id.starts_with("gpt-3.5") {
        return caps(
            VisionSupport::Unsupported,
            &[],
            None,
            Some(16_385),
            Some(4_096),
        );
    }

    // Anthropic Claude
    if id.contains("claude-opus-4") {
        return caps(
            VisionSupport::Supported,
            L_M_H_XH,
            Some(ReasoningEffort::Medium),
            Some(200_000),
            Some(32_000),
        );
    }
    if contains_any(
        &id,
        &[
            "claude-sonnet-4",
            "claude-haiku-4-5",
            "claude-haiku-4.5",
            "claude-4",
            "claude-3-7",
            "claude-3.7",
        ],
    ) {
        return caps(
            VisionSupport::Supported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(200_000),
            Some(64_000),
        );
    }
    if contains_any(&id, &["claude-3-5", "claude-3.5", "claude-3-"]) {
        return caps(
            VisionSupport::Supported,
            &[],
            None,
            Some(200_000),
            Some(8_192),
        );
    }

    // Google Gemini
    if contains_any(&id, &["gemini-3", "gemini-2.5"]) {
        return caps(
            VisionSupport::Supported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(1_048_576),
            Some(65_536),
        );
    }
    if contains_any(&id, &["gemini-2.0", "gemini-1.5", "gemini-pro-vision"]) {
        return caps(
            VisionSupport::Supported,
            &[],
            None,
            Some(1_048_576),
            Some(8_192),
        );
    }

    // DeepSeek
    if id.contains("deepseek-v4") {
        return caps(
            VisionSupport::Supported,
            L_H_XH,
            Some(ReasoningEffort::High),
            Some(1_048_576),
            Some(65_536),
        );
    }
    if contains_any(&id, &["deepseek-vl", "deepseek-flash"]) {
        return caps(
            VisionSupport::Supported,
            L_M_H,
            None,
            Some(1_048_576),
            Some(32_768),
        );
    }
    if contains_any(&id, &["deepseek-reasoner", "deepseek-r1"]) {
        return caps(
            VisionSupport::Unsupported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(128_000),
            Some(64_000),
        );
    }
    if contains_any(&id, &["deepseek-chat", "deepseek-v3", "deepseek-coder"]) {
        return caps(
            VisionSupport::Unsupported,
            &[],
            None,
            Some(128_000),
            Some(8_192),
        );
    }

    // GLM / Z.ai Coding Plan
    if contains_any(&id, &["glm-5.4", "glm-5.3-flash"]) {
        return caps(
            VisionSupport::Supported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(200_000),
            Some(128_000),
        );
    }
    if contains_any(&id, &["glm-4v", "glm-4.5v", "glm-4.6v"]) {
        return caps(
            VisionSupport::Supported,
            &[],
            None,
            Some(128_000),
            Some(16_384),
        );
    }
    if contains_any(&id, &["glm-5", "glm-4.7", "glm-4.6", "glm-4.5", "glm-z1"]) {
        let ctx = if id.contains("glm-5") || id.contains("glm-4.7") {
            200_000
        } else {
            128_000
        };
        return caps(
            VisionSupport::Unsupported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(ctx),
            Some(65_536),
        );
    }

    // Kimi / Moonshot
    if contains_any(&id, &["kimi-k2.5", "kimi-vl"]) {
        return caps(
            VisionSupport::Supported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(256_000),
            Some(32_768),
        );
    }
    if id.contains("moonshot-v1-vision") {
        return caps(
            VisionSupport::Supported,
            &[],
            None,
            Some(128_000),
            Some(8_192),
        );
    }
    if contains_any(&id, &["kimi-k3", "kimi-k2-thinking"]) {
        return caps(
            VisionSupport::Unsupported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(256_000),
            Some(32_768),
        );
    }
    if contains_any(&id, &["kimi-k2", "moonshot-v1"]) {
        let ctx = if id.contains("8k") {
            8_192
        } else if id.contains("32k") {
            32_768
        } else {
            128_000
        };
        return caps(
            VisionSupport::Unsupported,
            &[],
            None,
            Some(ctx),
            Some(8_192),
        );
    }

    // Qwen VL / Reasoning
    if contains_any(
        &id,
        &["qwen3-vl", "qwen2.5-vl", "qwen2.5vl", "qwen-vl", "qvq"],
    ) {
        let reasoning = id.contains("qvq") || id.contains("qwen3");
        return caps(
            VisionSupport::Supported,
            if reasoning { L_M_H } else { &[] },
            reasoning.then_some(ReasoningEffort::Medium),
            Some(128_000),
            Some(16_384),
        );
    }
    if contains_any(&id, &["qwen3", "qwq"]) {
        return caps(
            VisionSupport::Unsupported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(128_000),
            Some(32_768),
        );
    }

    // Grok
    if contains_any(&id, &["grok-4", "grok-3"]) {
        return caps(
            VisionSupport::Supported,
            L_M_H,
            Some(ReasoningEffort::Medium),
            Some(131_072),
            Some(32_768),
        );
    }
    if id.contains("grok-2-vision") {
        return caps(
            VisionSupport::Supported,
            &[],
            None,
            Some(32_768),
            Some(8_192),
        );
    }

    // Local / open VL models
    if contains_any(
        &id,
        &[
            "llava",
            "bakllava",
            "moondream",
            "minicpm-v",
            "pixtral",
            "llama3.2-vision",
            "llama-3.2-11b-vision",
            "llama-3.2-90b-vision",
            "llama-4",
            "gemma3",
            "gemma-3",
            "internvl",
            "cogvlm",
            "yi-vl",
            "molmo",
            "smolvlm",
            "vision",
            "-vl",
            "vl-",
            "_vl",
        ],
    ) {
        return caps(VisionSupport::Supported, &[], None, None, None);
    }

    // Known text-only local/open families
    if contains_any(
        &id,
        &[
            "qwen2.5-coder",
            "qwen2.5",
            "codellama",
            "starcoder",
            "llama3.1",
            "llama-3.1",
            "llama3.2",
            "llama3",
            "mistral",
            "mixtral",
            "phi-3",
            "phi-4",
            "yi-",
            "minimax",
        ],
    ) {
        return caps(VisionSupport::Unsupported, &[], None, None, None);
    }

    // Unknown custom model aliases remain permissive on both reasoning options and vision.
    caps(VisionSupport::Unknown, L_M_H, None, None, None)
}

pub fn resolve_model_capabilities_with_layer(
    model_id: &str,
    layer: ModelMetadataLayer,
    catalog_entry: Option<&CodexModelCatalogEntry>,
) -> ModelCapabilities {
    let mut caps = builtin_model_capabilities(model_id);

    if let Some(entry) = catalog_entry {
        if !entry.supported_reasoning_levels.is_empty() {
            let mut parsed: Vec<ReasoningEffort> = entry
                .supported_reasoning_levels
                .iter()
                .filter_map(|raw| parse_reasoning_effort_token(raw))
                .filter(|effort| *effort != ReasoningEffort::Default)
                .collect();
            parsed.sort_by_key(|effort| effort_rank(*effort));
            parsed.dedup();
            caps.supported_reasoning_efforts = parsed;
            caps.default_reasoning_effort = entry
                .default_reasoning_level
                .as_deref()
                .and_then(parse_reasoning_effort_token)
                .filter(|effort| *effort != ReasoningEffort::Default);
        } else if let Some(def) = entry
            .default_reasoning_level
            .as_deref()
            .and_then(parse_reasoning_effort_token)
            .filter(|effort| *effort != ReasoningEffort::Default)
        {
            caps.default_reasoning_effort = Some(def);
        }
        if caps.context_window.is_none() {
            caps.context_window = entry.context_window.or(entry.max_context_window);
        }
    }

    // 1. Personal manual override -> 2. Catalog / Remote /models detected metadata -> 3. Builtin rule chain.
    if let Some(manual) = layer.manual_vision {
        caps.vision = if manual {
            VisionSupport::Supported
        } else {
            VisionSupport::Unsupported
        };
    } else if let Some(upstream) = catalog_entry
        .and_then(|e| e.supports_vision)
        .or(layer.detected_vision)
    {
        caps.vision = if upstream {
            VisionSupport::Supported
        } else {
            VisionSupport::Unsupported
        };
    }

    if let Some(manual_ctx) = layer.manual_context_window.filter(|&n| n > 0) {
        caps.context_window = Some(manual_ctx);
    } else if let Some(detected_ctx) = layer.detected_context_window.filter(|&n| n > 0) {
        caps.context_window = Some(detected_ctx);
    }

    if let Some(manual_out) = layer.manual_max_output_tokens.filter(|&n| n > 0) {
        caps.max_output_tokens = Some(manual_out);
    } else if let Some(detected_out) = layer.detected_max_output_tokens.filter(|&n| n > 0) {
        caps.max_output_tokens = Some(detected_out);
    }

    caps
}

pub fn resolve_model_capabilities(
    model_id: &str,
    manual_vision_override: Option<bool>,
    detected_vision: Option<bool>,
    catalog_entry: Option<&CodexModelCatalogEntry>,
) -> ModelCapabilities {
    resolve_model_capabilities_with_layer(
        model_id,
        ModelMetadataLayer {
            manual_vision: manual_vision_override,
            detected_vision,
            ..Default::default()
        },
        catalog_entry,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_four_layer_vision_and_token_limit_precedence() {
        let catalog = CodexModelCatalogEntry {
            slug: "custom-model".into(),
            supports_vision: Some(true),
            context_window: Some(256_000),
            ..Default::default()
        };

        // Layer 1 manual override beats catalog & detected & builtin.
        let manual_off =
            resolve_model_capabilities("gpt-4o", Some(false), Some(true), Some(&catalog));
        assert_eq!(manual_off.vision, VisionSupport::Unsupported);

        let manual_on = resolve_model_capabilities("deepseek-chat", Some(true), Some(false), None);
        assert_eq!(manual_on.vision, VisionSupport::Supported);

        // Layer 2 catalog beats detected & builtin.
        let from_catalog =
            resolve_model_capabilities("deepseek-chat", None, Some(false), Some(&catalog));
        assert_eq!(from_catalog.vision, VisionSupport::Supported);

        // Layer 2 detected /models metadata beats builtin.
        let from_detected = resolve_model_capabilities("my-custom-vlm", None, Some(false), None);
        assert_eq!(from_detected.vision, VisionSupport::Unsupported);

        // Sparse personal overlay for context_window and max_output_tokens.
        let layered = resolve_model_capabilities_with_layer(
            "claude-sonnet-4-5",
            ModelMetadataLayer {
                manual_vision: None,
                detected_vision: Some(true),
                manual_context_window: Some(500_000),
                detected_context_window: Some(200_000),
                manual_max_output_tokens: None,
                detected_max_output_tokens: Some(64_000),
            },
            None,
        );
        assert_eq!(layered.context_window, Some(500_000));
        assert_eq!(layered.max_output_tokens, Some(64_000));
        assert_eq!(format_token_count_badge(200_000), "200K");
        assert_eq!(format_token_count_badge(131_072), "128K");
        assert_eq!(format_token_count_badge(1_048_576), "1M");

        // Layer 3 builtin family rules & unknown fallback.
        assert_eq!(
            builtin_model_capabilities("openai/gpt-5.3-codex").vision,
            VisionSupport::Supported
        );
        assert_eq!(
            builtin_model_capabilities("deepseek/deepseek-reasoner").vision,
            VisionSupport::Unsupported
        );
        assert_eq!(
            builtin_model_capabilities("qwen2.5-coder:32b").vision,
            VisionSupport::Unsupported
        );
        assert_eq!(
            builtin_model_capabilities("my-private-finetune-v1").vision,
            VisionSupport::Unknown
        );
    }

    #[test]
    fn resolves_and_clamps_reasoning_efforts() {
        let codex_caps = builtin_model_capabilities("gpt-5.3-codex");
        assert!(codex_caps.supports_reasoning());
        assert_eq!(
            codex_caps.default_reasoning_effort,
            Some(ReasoningEffort::Medium)
        );
        assert_eq!(
            codex_caps.clamp_effort(ReasoningEffort::XHigh),
            ReasoningEffort::XHigh
        );
        assert_eq!(
            codex_caps.clamp_effort(ReasoningEffort::Default),
            ReasoningEffort::Medium
        );

        let non_reasoning = builtin_model_capabilities("gpt-4o");
        assert!(!non_reasoning.supports_reasoning());
        assert_eq!(
            non_reasoning.clamp_effort(ReasoningEffort::High),
            ReasoningEffort::Default
        );

        let restricted_catalog = CodexModelCatalogEntry {
            slug: "gpt-custom".into(),
            default_reasoning_level: Some("high".into()),
            supported_reasoning_levels: vec!["medium".into(), "high".into()],
            ..Default::default()
        };
        let from_cat =
            resolve_model_capabilities("gpt-custom", None, None, Some(&restricted_catalog));
        assert_eq!(
            from_cat.supported_reasoning_efforts,
            vec![ReasoningEffort::Medium, ReasoningEffort::High]
        );
        assert_eq!(
            from_cat.default_reasoning_effort,
            Some(ReasoningEffort::High)
        );
        assert_eq!(
            from_cat.clamp_effort(ReasoningEffort::XHigh),
            ReasoningEffort::High
        );
        assert_eq!(
            from_cat.clamp_effort(ReasoningEffort::Low),
            ReasoningEffort::Medium
        );

        for slug in [
            "deepseek-v4-flash",
            "deepseek-v4.1-flash",
            "deepseek/deepseek-v4",
        ] {
            let ds_v4 = builtin_model_capabilities(slug);
            assert_eq!(
                ds_v4.supported_reasoning_efforts,
                vec![
                    ReasoningEffort::Low,
                    ReasoningEffort::High,
                    ReasoningEffort::XHigh,
                ]
            );
            assert_eq!(ds_v4.default_reasoning_effort, Some(ReasoningEffort::High));
            assert_eq!(
                ds_v4.clamp_effort(ReasoningEffort::Medium),
                ReasoningEffort::High
            );
            assert_eq!(
                ds_v4.clamp_effort(ReasoningEffort::Default),
                ReasoningEffort::High
            );
        }
    }
}
