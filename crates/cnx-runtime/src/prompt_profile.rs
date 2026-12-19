//! Opt-in, model-family prompt profile adapter for structured tool-calling consistency.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelPromptFamily {
    #[default]
    Generic,
    DeepSeek,
    Glm,
    Kimi,
    Qwen,
    MiniMax,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptProfileConfig {
    pub enabled: bool,
}

/// Detects a model family identifier from a configured model name or endpoint slug.
pub fn detect_model_prompt_family(model_id: &str) -> ModelPromptFamily {
    let lower = model_id.trim().to_ascii_lowercase();
    if lower.contains("deepseek") {
        ModelPromptFamily::DeepSeek
    } else if lower.contains("glm") || lower.contains("bigmodel") || lower.contains("zhipu") {
        ModelPromptFamily::Glm
    } else if lower.contains("kimi") || lower.contains("moonshot") {
        ModelPromptFamily::Kimi
    } else if lower.contains("qwen") || lower.contains("dashscope") {
        ModelPromptFamily::Qwen
    } else if lower.contains("minimax") {
        ModelPromptFamily::MiniMax
    } else {
        ModelPromptFamily::Generic
    }
}

/// Returns a concise optional system-prompt directive for the detected model family.
pub fn prompt_profile_directive(
    model_id: &str,
    config: PromptProfileConfig,
) -> Option<&'static str> {
    if !config.enabled {
        return None;
    }
    match detect_model_prompt_family(model_id) {
        ModelPromptFamily::DeepSeek => Some(
            "[Model Profile]: Keep final responses concise after reasoning. Emit strictly valid JSON tool arguments and verify file paths via tools before editing.",
        ),
        ModelPromptFamily::Glm => Some(
            "[Model Profile]: Verify tool outputs before asserting results. Prefer minimal targeted diffs and avoid fabricated symbols or unverified file paths.",
        ),
        ModelPromptFamily::Kimi => Some(
            "[Model Profile]: Ground claims directly in retrieved tool outputs. Keep plans brief, avoid re-reading unchanged files, and summarize concrete diffs concisely.",
        ),
        ModelPromptFamily::Qwen => Some(
            "[Model Profile]: Follow tool JSON schemas strictly. Batch independent read-only tool calls when appropriate and avoid repeating completed steps.",
        ),
        ModelPromptFamily::MiniMax => Some(
            "[Model Profile]: Keep tool arguments compact and well-formed. Confirm command exit status and test output before marking work complete.",
        ),
        ModelPromptFamily::Generic => None,
    }
}

/// Appends the model-family directive when enabled and applicable; leaves `base_prompt` unchanged otherwise.
pub fn apply_prompt_profile(
    base_prompt: &str,
    model_id: &str,
    config: PromptProfileConfig,
) -> String {
    let Some(directive) = prompt_profile_directive(model_id, config) else {
        return base_prompt.to_string();
    };
    if base_prompt.trim().is_empty() {
        directive.to_string()
    } else {
        format!("{base_prompt}\n\n{directive}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_model_families() {
        assert_eq!(
            detect_model_prompt_family("deepseek-reasoner"),
            ModelPromptFamily::DeepSeek
        );
        assert_eq!(detect_model_prompt_family("glm-5.4"), ModelPromptFamily::Glm);
        assert_eq!(
            detect_model_prompt_family("moonshot-v1-128k"),
            ModelPromptFamily::Kimi
        );
        assert_eq!(
            detect_model_prompt_family("kimi-k2"),
            ModelPromptFamily::Kimi
        );
        assert_eq!(
            detect_model_prompt_family("qwen3-coder"),
            ModelPromptFamily::Qwen
        );
        assert_eq!(
            detect_model_prompt_family("MiniMax-M2"),
            ModelPromptFamily::MiniMax
        );
        assert_eq!(
            detect_model_prompt_family("custom-local-model"),
            ModelPromptFamily::Generic
        );
    }

    #[test]
    fn respects_opt_in_flag_and_appends_directive() {
        let base = "Base instructions.";
        assert_eq!(
            apply_prompt_profile(base, "deepseek-chat", PromptProfileConfig::default()),
            base
        );
        let adapted = apply_prompt_profile(
            base,
            "deepseek-chat",
            PromptProfileConfig { enabled: true },
        );
        assert!(adapted.starts_with(base));
        assert!(adapted.contains("[Model Profile]:"));
        assert_eq!(
            apply_prompt_profile(
                base,
                "custom-local-model",
                PromptProfileConfig { enabled: true }
            ),
            base
        );
    }
}
