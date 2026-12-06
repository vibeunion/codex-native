//! Local LLM runtime auto-discovery & capability probing (Ollama, LM Studio, llama.cpp, vLLM).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredLocalModel {
    pub id: String,
    #[serde(default)]
    pub size_hint: Option<String>,
    pub likely_supports_tools: bool,
    pub likely_supports_vision: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredLocalProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub models: Vec<DiscoveredLocalModel>,
}

/// Heuristically infers `(supports_tools, supports_vision)` from a local model identifier.
pub fn infer_model_capabilities(model_id: &str) -> (bool, bool) {
    let lower = model_id.to_ascii_lowercase();
    let tools = [
        "qwen",
        "llama3",
        "llama-3",
        "mistral",
        "mixtral",
        "deepseek",
        "codestral",
        "command-r",
        "glm",
        "gpt",
        "claude",
        "gemma3",
        "devstral",
        "hermes",
    ]
    .iter()
    .any(|kw| lower.contains(kw));
    let vision = [
        "-vl",
        "vl-",
        "vision",
        "llava",
        "minicpm-v",
        "pixtral",
        "gemma3",
        "qwen2.5vl",
        "qwen3-vl",
        "moondream",
    ]
    .iter()
    .any(|kw| lower.contains(kw));
    (tools, vision)
}

fn format_bytes_gb(bytes: u64) -> String {
    let gb = (bytes as f64) / 1_073_741_824.0;
    format!("{gb:.1} GB")
}

pub fn parse_ollama_tags_json(raw: &str) -> Vec<DiscoveredLocalModel> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(models) = val.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    models
        .iter()
        .filter_map(|m| {
            let id = m
                .get("name")
                .or_else(|| m.get("model"))
                .and_then(Value::as_str)?
                .trim()
                .to_string();
            if id.is_empty() {
                return None;
            }
            let size_hint = m.get("size").and_then(Value::as_u64).map(format_bytes_gb);
            let (likely_supports_tools, likely_supports_vision) = infer_model_capabilities(&id);
            Some(DiscoveredLocalModel {
                id,
                size_hint,
                likely_supports_tools,
                likely_supports_vision,
            })
        })
        .collect()
}

pub fn parse_openai_models_json(raw: &str) -> Vec<DiscoveredLocalModel> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(data) = val.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    data.iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(Value::as_str)?.trim().to_string();
            if id.is_empty() {
                return None;
            }
            let (likely_supports_tools, likely_supports_vision) = infer_model_capabilities(&id);
            Some(DiscoveredLocalModel {
                id,
                size_hint: None,
                likely_supports_tools,
                likely_supports_vision,
            })
        })
        .collect()
}

fn shared_local_llm_client() -> Option<reqwest::Client> {
    static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_secs(1))
                .timeout(Duration::from_secs(2))
                .pool_idle_timeout(Duration::from_secs(60))
                .build()
                .ok()
        })
        .clone()
}

/// Probes common localhost inference servers (`Ollama`, `LM Studio`, `llama.cpp`, `vLLM`) without proxy.
pub async fn discover_local_llm_providers() -> Vec<DiscoveredLocalProvider> {
    let Some(client) = shared_local_llm_client() else {
        return Vec::new();
    };

    let probes: [(&str, &str, &str, &str, bool); 4] = [
        (
            "ollama",
            "Ollama (Local)",
            "http://127.0.0.1:11434/api/tags",
            "http://127.0.0.1:11434/v1",
            true,
        ),
        (
            "lm-studio",
            "LM Studio",
            "http://127.0.0.1:1234/v1/models",
            "http://127.0.0.1:1234/v1",
            false,
        ),
        (
            "llama-cpp",
            "llama.cpp Server",
            "http://127.0.0.1:8080/v1/models",
            "http://127.0.0.1:8080/v1",
            false,
        ),
        (
            "vllm",
            "vLLM Local",
            "http://127.0.0.1:8000/v1/models",
            "http://127.0.0.1:8000/v1",
            false,
        ),
    ];

    let futures = probes
        .into_iter()
        .map(|(id, name, probe_url, base_url, is_ollama)| {
            let c = client.clone();
            async move {
                let resp = c.get(probe_url).send().await.ok()?;
                if !resp.status().is_success() {
                    return None;
                }
                let body = crate::proxy::read_response_text_bounded(resp, 1024 * 1024)
                    .await
                    .ok()?;
                let models = if is_ollama {
                    parse_ollama_tags_json(&body)
                } else {
                    parse_openai_models_json(&body)
                };
                Some(DiscoveredLocalProvider {
                    id: id.into(),
                    name: name.into(),
                    base_url: base_url.into(),
                    models,
                })
            }
        });

    futures::future::join_all(futures)
        .await
        .into_iter()
        .flatten()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ollama_and_openai_models_and_infers_capabilities() {
        let ollama_raw = r#"{"models":[{"name":"qwen2.5-coder:32b","size":19327352832},{"name":"qwen2.5vl:7b","size":4294967296}]}"#;
        let ollama = parse_ollama_tags_json(ollama_raw);
        assert_eq!(ollama.len(), 2);
        assert_eq!(ollama[0].id, "qwen2.5-coder:32b");
        assert!(ollama[0].likely_supports_tools);
        assert!(!ollama[0].likely_supports_vision);
        assert!(ollama[1].likely_supports_vision);
        assert!(ollama[0].size_hint.as_deref().unwrap_or("").contains("GB"));

        let lm_raw = r#"{"data":[{"id":"deepseek-r1-distill-qwen-14b"}]}"#;
        let lm = parse_openai_models_json(lm_raw);
        assert_eq!(lm.len(), 1);
        assert!(lm[0].likely_supports_tools);
    }
}
