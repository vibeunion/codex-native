//! Agent-Ready Web protocol support (`discover_site` and `call_page_tool`).
//!
//! Tier 1: Live in-page W3C WebMCP (`document.modelContext`: `getTools` / `executeTool`).
//! Tier 2: Static/dynamic `/.well-known/model-context.json` manifest + `/llms.txt` map +
//!         deterministic URL query filter jump construction.
//! Tier 3: Existing A11y `snapshot` fallback when no machine-readable contract is present.

use super::BrowserBackend;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

const DEFAULT_MAX_LLMS_CHARS: usize = 12_000;
const MAX_ALLOWED_LLMS_CHARS: usize = 48_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteDiscoveryOptions {
    pub max_llms_chars: usize,
}

impl Default for SiteDiscoveryOptions {
    fn default() -> Self {
        Self {
            max_llms_chars: DEFAULT_MAX_LLMS_CHARS,
        }
    }
}

/// Builds a deterministic list/filter jump URL supporting both History SPA (`/orders?q=...`)
/// and Hash SPA (`#/orders?q=...`) routing conventions advertised in `model-context.json`.
pub fn build_query_jump_url(
    origin_or_base: &str,
    route_path: &str,
    query_params: &Map<String, Value>,
    hash_routing: bool,
) -> String {
    let base = origin_or_base.trim_end_matches('/');
    let clean_route = if route_path.starts_with('/') {
        route_path.to_string()
    } else {
        format!("/{route_path}")
    };

    let mut pairs: Vec<(String, String)> = Vec::new();
    for (key, val) in query_params {
        let encoded_val = match val {
            Value::Null => continue,
            Value::String(s) if s.trim().is_empty() => continue,
            Value::String(s) => url_encode_component(s.trim()),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            other => url_encode_component(&other.to_string()),
        };
        pairs.push((url_encode_component(key), encoded_val));
    }
    pairs.sort_by(|a, b| a.0.cmp(&b.0));

    let query_suffix = if pairs.is_empty() {
        String::new()
    } else {
        let joined = pairs
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&");
        format!("?{joined}")
    };

    if hash_routing {
        format!("{base}/#{clean_route}{query_suffix}")
    } else {
        format!("{base}{clean_route}{query_suffix}")
    }
}

fn url_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Evaluates an in-tab discovery probe collecting live WebMCP tools,
/// same-origin `/.well-known/model-context.json`, and `/llms.txt`.
pub async fn discover_site_capabilities(
    backend: &dyn BrowserBackend,
    options: SiteDiscoveryOptions,
) -> Result<Value> {
    let max_chars = options.max_llms_chars.clamp(512, MAX_ALLOWED_LLMS_CHARS);
    let script = format!(
        r#"
        (async () => {{
          const maxChars = {max_chars};
          const fetchTextSafe = async (path, asJson) => {{
            try {{
              const controller = new AbortController();
              const timer = setTimeout(() => controller.abort(), 3500);
              const res = await fetch(path, {{
                method: 'GET',
                credentials: 'same-origin',
                signal: controller.signal,
                headers: {{ Accept: asJson ? 'application/json' : 'text/plain, text/markdown, */*' }}
              }});
              clearTimeout(timer);
              if (!res.ok) return null;
              const ct = (res.headers.get('content-type') || '').toLowerCase();
              if (asJson) {{
                if (!ct.includes('json')) return null;
                return await res.json();
              }}
              if (ct.includes('text/html')) return null;
              const txt = await res.text();
              return txt.length > maxChars ? txt.slice(0, maxChars) + '\n...[truncated]' : txt;
            }} catch {{
              return null;
            }}
          }};

          const collectLiveTools = async () => {{
            const docCtx = typeof document !== 'undefined' ? document.modelContext : undefined;
            if (docCtx && typeof docCtx.getTools === 'function') {{
              try {{ return {{ provider: 'document.modelContext', tools: await docCtx.getTools() }}; }} catch {{}}
            }}
            if (docCtx && typeof docCtx.listTools === 'function') {{
              try {{ return {{ provider: 'document.modelContext', tools: await docCtx.listTools() }}; }} catch {{}}
            }}
            return {{ provider: null, tools: [] }};
          }};

          const [manifest, llmsTxt, live] = await Promise.all([
            fetchTextSafe('/.well-known/model-context.json', true),
            fetchTextSafe('/llms.txt', false),
            collectLiveTools()
          ]);

          const recommendedTier = live.tools.length > 0
            ? 'tier1_webmcp_live_tools'
            : (manifest || llmsTxt)
              ? 'tier2_url_query_and_manifest'
              : 'tier3_semantic_a11y_snapshot';

          return {{
            url: typeof location !== 'undefined' ? location.href : '',
            origin: typeof location !== 'undefined' ? location.origin : '',
            recommended_tier: recommendedTier,
            live_bridge_provider: live.provider,
            live_page_tools: live.tools,
            model_context_manifest: manifest,
            llms_txt: llmsTxt
          }};
        }})()
        "#
    );

    let eval_res = backend.eval(&script, true).await?;
    Ok(normalize_eval_payload(eval_res.value))
}

/// Invokes a live in-page WebMCP tool with mandatory
/// agent-side confirmation gating for mutating or destructive tools.
pub async fn call_live_page_tool(
    backend: &dyn BrowserBackend,
    tool_name: &str,
    tool_args: &Value,
    user_confirmed: bool,
) -> Result<Value> {
    let trimmed_name = tool_name.trim();
    if trimmed_name.is_empty() {
        bail!("call_page_tool requires a non-empty 'tool_name'");
    }
    if !tool_args.is_object() && !tool_args.is_null() {
        bail!("call_page_tool 'tool_args' must be a JSON object");
    }

    let name_json = serde_json::to_string(trimmed_name)?;
    let args_json = if tool_args.is_null() {
        "{}".to_string()
    } else {
        serde_json::to_string(tool_args)?
    };
    let confirmed_literal = if user_confirmed { "true" } else { "false" };

    let script = format!(
        r#"
        (async () => {{
          const toolName = {name_json};
          const toolArgs = {args_json};
          const userConfirmed = {confirmed_literal};

          const docCtx = typeof document !== 'undefined' ? document.modelContext : undefined;
          if (!docCtx) {{
            return {{
              ok: false,
              status: 'bridge_unavailable',
              tool: toolName,
              error: 'No W3C document.modelContext registry is active on this page. Fall back to URL query navigation or snapshot.'
            }};
          }}

          const listAll = async () => {{
            if (typeof docCtx.getTools === 'function') return await docCtx.getTools();
            if (typeof docCtx.listTools === 'function') return docCtx.listTools();
            return [];
          }};

          const allTools = await listAll();
          const descriptor = allTools.find((t) => t && t.name === toolName);

          if (!descriptor) {{
            return {{
              ok: false,
              status: 'not_found',
              tool: toolName,
              available_tools: allTools.map((t) => t.name),
              error: `Page tool '${{toolName}}' is not registered on the current route.`
            }};
          }}

          const ann = descriptor.annotations || {{}};
          const needsConfirm = Boolean(
            ann.consequentialHint ||
            ann.requiresConfirmation ||
            ann.destructiveHint
          );

          if (needsConfirm && !userConfirmed) {{
            return {{
              ok: false,
              status: 'confirmation_required',
              tool: toolName,
              annotations: ann,
              proposed_arguments: toolArgs,
              instruction: 'Present the prefilled draft or target records to the user and ask for explicit approval before re-calling call_page_tool with user_confirmed=true.'
            }};
          }}

          if (typeof docCtx.executeTool === 'function') {{
            const rawJson = await docCtx.executeTool(descriptor, toolArgs);
            let parsed = rawJson;
            if (typeof rawJson === 'string') {{
              try {{ parsed = JSON.parse(rawJson); }} catch {{}}
            }}
            return {{ ok: true, status: 'executed', tool: toolName, data: parsed, annotations: ann }};
          }}
          return {{ ok: false, status: 'bridge_unavailable', tool: toolName, error: 'document.modelContext lacks executeTool().' }};
        }})()
        "#
    );

    let eval_res = backend.eval(&script, true).await?;
    Ok(normalize_eval_payload(eval_res.value))
}

fn normalize_eval_payload(raw: Value) -> Value {
    if let Some(inner) = raw
        .get("result")
        .and_then(|r| r.get("value"))
        .filter(|v| !v.is_null())
    {
        return inner.clone();
    }
    if let Some(inner) = raw.get("value").filter(|v| !v.is_null()) {
        if raw.get("ok").is_none() && raw.get("recommended_tier").is_none() {
            return inner.clone();
        }
    }
    json!(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::browser::{
        BrowserClickOptions, BrowserEvalResult, BrowserOpenOptions, BrowserScreenshot,
        BrowserScreenshotOptions, BrowserSnapshot, BrowserTool, BrowserTypeOptions,
    };
    use crate::tools::Tool;
    use async_trait::async_trait;
    use std::sync::{Arc, Mutex};

    struct FakeWebMcpBackend {
        last_expression: Mutex<String>,
        mode: &'static str,
    }

    #[async_trait]
    impl BrowserBackend for FakeWebMcpBackend {
        async fn open(&self, _options: BrowserOpenOptions) -> Result<String> {
            Ok("ok".into())
        }

        async fn navigate(&self, url: &str, _timeout_secs: u64) -> Result<(String, String)> {
            Ok((url.into(), "Title".into()))
        }

        async fn snapshot(
            &self,
            _max_nodes: usize,
            _include_text: bool,
            _viewport_only: bool,
        ) -> Result<BrowserSnapshot> {
            Ok(BrowserSnapshot {
                url: "https://app.internal".into(),
                title: "Console".into(),
                viewport_width: 1280,
                viewport_height: 720,
                nodes: vec![],
                text_excerpt: None,
            })
        }

        async fn click(&self, _options: BrowserClickOptions) -> Result<String> {
            Ok("clicked".into())
        }

        async fn type_text(&self, _options: BrowserTypeOptions) -> Result<String> {
            Ok("typed".into())
        }

        async fn screenshot(
            &self,
            _options: BrowserScreenshotOptions,
        ) -> Result<BrowserScreenshot> {
            anyhow::bail!("unused")
        }

        async fn eval(&self, expression: &str, _await_promise: bool) -> Result<BrowserEvalResult> {
            *self.last_expression.lock().expect("mutex") = expression.to_string();
            let value = match self.mode {
                "discover_tier1" => json!({
                    "result": {
                        "value": {
                            "url": "https://app.internal/#/orders",
                            "recommended_tier": "tier1_webmcp_live_tools",
                            "live_bridge_provider": "document.modelContext",
                            "live_page_tools": [
                                { "name": "orders_filter" },
                                { "name": "orders_fill" },
                                { "name": "orders_submit" }
                            ],
                            "llms_txt": "# Orders Workbench"
                        }
                    }
                }),
                "unconfirmed_submit" => {
                    assert!(expression.contains("const userConfirmed = false;"));
                    json!({
                        "ok": false,
                        "status": "confirmation_required",
                        "tool": "orders_submit"
                    })
                }
                "confirmed_submit" => {
                    assert!(expression.contains("const userConfirmed = true;"));
                    json!({
                        "ok": true,
                        "status": "executed",
                        "tool": "orders_submit",
                        "data": { "submitted": true }
                    })
                }
                _ => json!({}),
            };
            Ok(BrowserEvalResult { value })
        }

        async fn close(&self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn builds_deterministic_history_and_hash_query_jump_urls() {
        let mut params = Map::new();
        params.insert("status".into(), json!("in_progress"));
        params.insert("q".into(), json!("FA 2026"));
        params.insert("page".into(), json!(1));
        params.insert("empty".into(), json!("  "));

        assert_eq!(
            build_query_jump_url("https://console.internal/", "/orders", &params, false),
            "https://console.internal/orders?page=1&q=FA%202026&status=in_progress"
        );
        assert_eq!(
            build_query_jump_url("https://console.internal", "orders", &params, true),
            "https://console.internal/#/orders?page=1&q=FA%202026&status=in_progress"
        );
    }

    #[tokio::test]
    async fn browser_tool_dispatches_discover_site_and_confirmation_gated_page_tools() {
        let dir = tempfile::tempdir().expect("tempdir");

        let discover_tool = BrowserTool::with_backend(
            dir.path(),
            Arc::new(FakeWebMcpBackend {
                last_expression: Mutex::new(String::new()),
                mode: "discover_tier1",
            }),
        );
        let raw_discover = discover_tool
            .execute(json!({ "action": "discover_site" }))
            .await
            .expect("discover_site");
        let parsed_discover: Value = serde_json::from_str(&raw_discover).expect("valid json");
        assert_eq!(
            parsed_discover["recommended_tier"],
            "tier1_webmcp_live_tools"
        );
        assert_eq!(
            parsed_discover["live_page_tools"].as_array().map(Vec::len),
            Some(3)
        );

        let blocked_tool = BrowserTool::with_backend(
            dir.path(),
            Arc::new(FakeWebMcpBackend {
                last_expression: Mutex::new(String::new()),
                mode: "unconfirmed_submit",
            }),
        );
        let raw_blocked = blocked_tool
            .execute(json!({
                "action": "call_page_tool",
                "tool_name": "orders_submit",
                "tool_args": {}
            }))
            .await
            .expect("call_page_tool gate");
        let parsed_blocked: Value = serde_json::from_str(&raw_blocked).expect("valid json");
        assert_eq!(parsed_blocked["ok"], false);
        assert_eq!(parsed_blocked["status"], "confirmation_required");

        let confirmed_tool = BrowserTool::with_backend(
            dir.path(),
            Arc::new(FakeWebMcpBackend {
                last_expression: Mutex::new(String::new()),
                mode: "confirmed_submit",
            }),
        );
        let raw_confirmed = confirmed_tool
            .execute(json!({
                "action": "call_page_tool",
                "tool_name": "orders_submit",
                "tool_args": {},
                "user_confirmed": true
            }))
            .await
            .expect("call_page_tool confirmed");
        let parsed_confirmed: Value = serde_json::from_str(&raw_confirmed).expect("valid json");
        assert_eq!(parsed_confirmed["ok"], true);
        assert_eq!(parsed_confirmed["status"], "executed");
    }
}
