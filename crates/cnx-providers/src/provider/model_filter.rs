use serde_json::Value;

use super::FetchedModelInfo;

/// Returns true when a raw `/models` JSON entry is explicitly flagged as
/// deprecated, retired, offline, disabled, hidden, or a non-chat utility model.
pub fn should_exclude_raw_model_entry(item: &Value, model_id: &str) -> bool {
    for flag in [
        "deprecated",
        "is_deprecated",
        "retired",
        "is_retired",
        "disabled",
        "archived",
        "deleted",
    ] {
        if item.get(flag).and_then(Value::as_bool) == Some(true) {
            return true;
        }
    }

    for status_key in ["status", "lifecycle", "lifecycle_status", "state"] {
        if let Some(raw) = item.get(status_key).and_then(Value::as_str) {
            let lower = raw.trim().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "deprecated"
                    | "retired"
                    | "sunset"
                    | "offline"
                    | "disabled"
                    | "archived"
                    | "deleted"
                    | "unavailable"
                    | "decommissioned"
                    | "eol"
            ) {
                return true;
            }
        }
    }

    if let Some(vis) = item.get("visibility").and_then(Value::as_str) {
        let lower = vis.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "hide" | "hidden" | "internal") {
            return true;
        }
    }

    for type_key in ["type", "model_type", "category", "task"] {
        if let Some(raw) = item.get(type_key).and_then(Value::as_str) {
            let lower = raw.trim().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "embedding"
                    | "embeddings"
                    | "rerank"
                    | "reranker"
                    | "audio"
                    | "speech"
                    | "tts"
                    | "asr"
                    | "transcription"
                    | "image"
                    | "image_generation"
                    | "video"
                    | "video_generation"
                    | "moderation"
            ) {
                return true;
            }
        }
    }

    is_non_chat_utility_model_id(model_id)
}

/// Returns true when a model identifier corresponds to a non-chat utility endpoint
/// (embeddings, rerankers, TTS/ASR audio, image/video generators, moderation, or legacy completions).
pub fn is_non_chat_utility_model_id(model_id: &str) -> bool {
    let slug = normalized_model_slug(model_id);
    if slug.is_empty() {
        return true;
    }

    if matches!(
        slug.as_str(),
        "babbage-002" | "davinci-002" | "aqa" | "embedding" | "rerank" | "whisper"
    ) {
        return true;
    }

    let prefixes = [
        "text-embedding",
        "embedding-",
        "embeddings-",
        "bge-large",
        "bge-base",
        "bge-small",
        "bge-m3",
        "bge-reranker",
        "jina-embeddings",
        "voyage-",
        "rerank-",
        "reranker-",
        "tts-",
        "cosyvoice",
        "whisper-",
        "whisper.",
        "paraformer",
        "sensevoice",
        "dall-e",
        "gpt-image-",
        "imagen-",
        "cogview",
        "flux-",
        "stable-diffusion",
        "sdxl",
        "wanx",
        "cogvideo",
        "veo-",
        "sora",
        "kling-",
        "omni-moderation",
        "text-moderation",
        "llama-guard",
        "text-davinci-",
        "code-davinci-",
        "gpt-3.5-turbo-instruct",
    ];
    if prefixes.iter().any(|p| slug.starts_with(p)) {
        return true;
    }

    let substrings = [
        "-embedding-",
        "-embeddings-",
        "-rerank-",
        "-reranker-",
        "-transcribe",
        "-moderation",
    ];
    if substrings.iter().any(|s| slug.contains(s)) {
        return true;
    }

    let suffixes = [
        "-embedding",
        "-embeddings",
        "-rerank",
        "-reranker",
        "-tts",
        "-asr",
    ];
    suffixes.iter().any(|s| slug.ends_with(s))
}

fn normalized_model_slug(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let without_models = trimmed.strip_prefix("models/").unwrap_or(&trimmed);
    let base = without_models
        .rsplit_once('/')
        .map(|(_, tail)| tail)
        .unwrap_or(without_models);
    base.trim().to_string()
}

/// Parses GLM family `(major, minor)` generation numbers from a normalized slug.
/// Examples:
/// - `glm-5.4` -> `Some((5, 4))`
/// - `glm-5.3-flash` -> `Some((5, 3))`
/// - `glm-5` / `glm-5-turbo` -> `Some((5, 0))`
/// - `glm-4.7` -> `Some((4, 7))`
/// - `glm-4v-plus` -> `Some((4, 0))`
fn parse_glm_version(slug: &str) -> Option<(u32, u32)> {
    if slug.starts_with("chatglm") || slug.starts_with("codegeex") {
        return Some((3, 0));
    }
    let rest = slug.strip_prefix("glm-")?;
    if rest.starts_with("z1") || rest.starts_with("zero") {
        return Some((4, 5));
    }
    let mut chars = rest.chars().peekable();
    let mut major_str = String::new();
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_digit() {
            major_str.push(ch);
            chars.next();
        } else {
            break;
        }
    }
    if major_str.is_empty() {
        return None;
    }
    let major: u32 = major_str.parse().ok()?;
    let minor = if chars.peek() == Some(&'.') {
        chars.next();
        let mut minor_str = String::new();
        while let Some(&ch) = chars.peek() {
            if ch.is_ascii_digit() {
                minor_str.push(ch);
                chars.next();
            } else {
                break;
            }
        }
        minor_str.parse::<u32>().unwrap_or(0)
    } else {
        0
    };
    Some((major, minor))
}

/// Strips trailing release snapshot dates (`-YYYY-MM-DD`, `-YYYYMMDD`, or `-MMDD` on legacy models)
/// and returns the canonical undated alias when present.
fn strip_dated_snapshot_suffix(slug: &str) -> Option<&str> {
    if let Some(split) = slug.len().checked_sub(11) {
        if split > 0 && slug.is_char_boundary(split) {
            let tail = &slug[split..];
            let bytes = tail.as_bytes();
            if bytes[0] == b'-'
                && bytes[1..5].iter().all(u8::is_ascii_digit)
                && bytes[5] == b'-'
                && bytes[6..8].iter().all(u8::is_ascii_digit)
                && bytes[8] == b'-'
                && bytes[9..11].iter().all(u8::is_ascii_digit)
                && tail.starts_with("-202")
            {
                return Some(&slug[..split]);
            }
        }
    }
    if let Some(split) = slug.len().checked_sub(9) {
        if split > 0 && slug.is_char_boundary(split) {
            let tail = &slug[split..];
            let bytes = tail.as_bytes();
            if bytes[0] == b'-'
                && bytes[1..9].iter().all(u8::is_ascii_digit)
                && tail.starts_with("-202")
            {
                return Some(&slug[..split]);
            }
        }
    }
    if let Some(split) = slug.len().checked_sub(5) {
        if split > 0 && slug.is_char_boundary(split) {
            let tail = &slug[split..];
            let bytes = tail.as_bytes();
            if bytes[0] == b'-' && bytes[1..5].iter().all(u8::is_ascii_digit) {
                let month: u32 = tail[1..3].parse().unwrap_or(0);
                let day: u32 = tail[3..5].parse().unwrap_or(0);
                if (1..=12).contains(&month) && (1..=31).contains(&day) {
                    return Some(&slug[..split]);
                }
            }
        }
    }
    None
}

fn is_claude_v4_or_newer(slug: &str) -> bool {
    slug.starts_with("claude-4")
        || slug.starts_with("claude-5")
        || slug.starts_with("claude-sonnet-4")
        || slug.starts_with("claude-opus-4")
        || slug.starts_with("claude-haiku-4")
        || slug.starts_with("claude-sonnet-5")
        || slug.starts_with("claude-opus-5")
        || slug.starts_with("claude-haiku-5")
}

/// Evaluates whether `model_id` is superseded by newer generations in the same gateway response.
pub fn is_superseded_gateway_model(model_id: &str, peer_ids: &[&str]) -> bool {
    let slug = normalized_model_slug(model_id);
    if slug.is_empty() {
        return true;
    }

    let peer_slugs: Vec<String> = peer_ids
        .iter()
        .map(|id| normalized_model_slug(id))
        .filter(|s| !s.is_empty())
        .collect();

    // 1. Dated snapshot deduplication when the undated rolling alias is present.
    if let Some(undated) = strip_dated_snapshot_suffix(&slug) {
        if peer_slugs.iter().any(|p| p == undated) {
            return true;
        }
    }

    // 2. GLM / Z.ai Coding Plan generation pruning.
    // Gateways such as `open.bigmodel.cn/api/coding/paas/v4/models` return historical
    // GLM-4.5 / 4.6 / 4.7 and early GLM-5 / 5-turbo / 5.1 / 5.2 alongside active GLM-5.4 / 5.3.
    if let Some((major, minor)) = parse_glm_version(&slug) {
        let max_score = peer_slugs
            .iter()
            .filter_map(|p| parse_glm_version(p))
            .map(|(maj, min)| maj * 100 + min)
            .max()
            .unwrap_or(0);
        let score = major * 100 + minor;
        if max_score >= 503 {
            // Keep the active 5.3+ window (e.g. glm-5.4, glm-5.3, glm-5.3-flash).
            return score < max_score.saturating_sub(1);
        }
        if max_score >= 500 && major < 5 {
            // When GLM-5.x is available on the gateway, GLM-3/4/ChatGLM/CodeGeeX are legacy.
            return true;
        }
        if max_score >= 407 && score < 407 {
            return true;
        }
    }

    // 3. OpenAI generation pruning.
    let has_gpt5_or_newer = peer_slugs
        .iter()
        .any(|p| p.starts_with("gpt-5") || p.starts_with("gpt-6"));
    if has_gpt5_or_newer
        && (slug.starts_with("gpt-3.5")
            || slug == "gpt-4"
            || slug.starts_with("gpt-4-turbo")
            || slug.starts_with("gpt-4-vision")
            || slug.starts_with("gpt-4-32k")
            || slug.starts_with("gpt-4-0")
            || slug.starts_with("gpt-4-1106")
            || slug.starts_with("gpt-4o")
            || slug == "chatgpt-4o-latest"
            || slug.starts_with("o1-preview")
            || slug.starts_with("o1-mini"))
    {
        return true;
    }

    // 4. Anthropic Claude generation pruning.
    let has_claude4_or_newer = peer_slugs.iter().any(|p| is_claude_v4_or_newer(p));
    if has_claude4_or_newer
        && (slug.starts_with("claude-instant")
            || slug.starts_with("claude-2")
            || slug.starts_with("claude-3-")
            || slug.starts_with("claude-3."))
    {
        return true;
    }

    // 5. Google Gemini generation pruning.
    let has_gemini_25_or_newer = peer_slugs
        .iter()
        .any(|p| p.starts_with("gemini-2.5") || p.starts_with("gemini-3"));
    if has_gemini_25_or_newer
        && (slug == "gemini-pro"
            || slug == "gemini-pro-vision"
            || slug.starts_with("gemini-1.0")
            || slug.starts_with("gemini-1.5")
            || slug.starts_with("gemini-2.0")
            || slug.starts_with("gemini-exp-"))
    {
        return true;
    }

    // 6. DeepSeek generation pruning.
    let has_deepseek_current = peer_slugs.iter().any(|p| {
        p == "deepseek-chat"
            || p == "deepseek-reasoner"
            || p.starts_with("deepseek-v3")
            || p.starts_with("deepseek-v4")
            || p.starts_with("deepseek-r1")
    });
    if has_deepseek_current
        && (slug == "deepseek-coder"
            || slug.starts_with("deepseek-coder-v2")
            || slug.starts_with("deepseek-v2")
            || slug.starts_with("deepseek-llm"))
    {
        return true;
    }

    // 7. Moonshot / Kimi generation pruning.
    let has_kimi_k2_or_newer = peer_slugs
        .iter()
        .any(|p| p.starts_with("kimi-k2") || p.starts_with("kimi-k3"));
    has_kimi_k2_or_newer && slug.starts_with("moonshot-v1-")
}

/// Computes a descending priority score so flagship latest-generation models sort first
/// when a channel is auto-populated from a gateway.
fn model_recency_rank(model_id: &str) -> (u32, u8) {
    let slug = normalized_model_slug(model_id);
    if let Some((major, minor)) = parse_glm_version(&slug) {
        // Flagship base tier ranks ahead of `-flash` / `-air` / `-lite` within the same generation.
        let tier = if slug.contains("flash") || slug.contains("air") || slug.contains("lite") {
            0
        } else {
            1
        };
        return (major * 100 + minor, tier);
    }
    if let Some(rest) = slug.strip_prefix("gpt-") {
        let digits: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if let Some((maj_s, min_s)) = digits.split_once('.') {
            if let (Ok(maj), Ok(min)) = (maj_s.parse::<u32>(), min_s.parse::<u32>()) {
                let tier = if slug.contains("mini") || slug.contains("nano") {
                    0
                } else {
                    1
                };
                return (maj * 100 + min, tier);
            }
        } else if let Ok(maj) = digits.parse::<u32>() {
            let tier = if slug.contains("mini") || slug.contains("nano") {
                0
            } else {
                1
            };
            return (maj * 100, tier);
        }
    }
    (0, 0)
}

/// Filters a gateway `/models` list down to active current-generation chat/coding models,
/// ordered with flagship generations first. Never returns an empty list if `models` is non-empty.
pub fn filter_active_gateway_models(models: &[FetchedModelInfo]) -> Vec<FetchedModelInfo> {
    if models.is_empty() {
        return Vec::new();
    }
    let peer_ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    let mut active: Vec<FetchedModelInfo> = models
        .iter()
        .filter(|m| !is_superseded_gateway_model(&m.id, &peer_ids))
        .cloned()
        .collect();
    if active.is_empty() {
        active = models.to_vec();
    }
    active.sort_by(|a, b| {
        model_recency_rank(&b.id)
            .cmp(&model_recency_rank(&a.id))
            .then_with(|| a.id.cmp(&b.id))
    });
    active
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::parse_fetched_model_info;
    use serde_json::json;

    #[test]
    fn glm_coding_plan_13_model_gateway_payload_prunes_legacy_and_ranks_flagship_first() {
        // Mirrors the 13-model `/api/coding/paas/v4/models` list returned by Z.ai / BigModel.
        let raw_ids = [
            "glm-4.5",
            "glm-4.5-air",
            "glm-4.5-flash",
            "glm-4.5v",
            "glm-4.6",
            "glm-4.7",
            "glm-5",
            "glm-5-turbo",
            "glm-5.1",
            "glm-5.2",
            "glm-5.3",
            "glm-5.3-flash",
            "glm-5.4",
        ];
        let parsed: Vec<FetchedModelInfo> = raw_ids
            .iter()
            .filter_map(|id| parse_fetched_model_info(&json!({ "id": id })))
            .collect();
        assert_eq!(parsed.len(), 13);

        let active = filter_active_gateway_models(&parsed);
        let active_ids: Vec<&str> = active.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(active_ids, vec!["glm-5.4", "glm-5.3", "glm-5.3-flash"]);
    }

    #[test]
    fn parse_fetched_model_info_excludes_explicit_deprecated_and_non_chat_utility_models() {
        assert!(parse_fetched_model_info(&json!({
            "id": "glm-4-legacy",
            "deprecated": true
        }))
        .is_none());
        assert!(parse_fetched_model_info(&json!({
            "id": "glm-4-offline",
            "status": "retired"
        }))
        .is_none());
        assert!(parse_fetched_model_info(&json!({
            "id": "text-embedding-3-large"
        }))
        .is_none());
        assert!(parse_fetched_model_info(&json!({
            "id": "cogview-4"
        }))
        .is_none());
        assert!(parse_fetched_model_info(&json!({
            "id": "whisper-1"
        }))
        .is_none());
        // Active chat model with a future sunset field (not boolean deprecated) stays visible.
        assert!(parse_fetched_model_info(&json!({
            "id": "glm-5.4",
            "status": "active"
        }))
        .is_some());
    }

    #[test]
    fn dated_snapshots_and_cross_vendor_legacy_generations_are_superseded() {
        let raw = [
            "claude-sonnet-4-5",
            "claude-3-5-sonnet-20241022",
            "claude-sonnet-4-5-20250929",
        ];
        let infos: Vec<FetchedModelInfo> = raw
            .iter()
            .map(|id| FetchedModelInfo {
                id: (*id).to_string(),
                ..Default::default()
            })
            .collect();
        let active = filter_active_gateway_models(&infos);
        let ids: Vec<&str> = active.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["claude-sonnet-4-5"]);
    }
}
