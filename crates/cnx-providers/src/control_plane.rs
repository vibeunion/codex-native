//! Control-plane adapters: Standalone (no server) and Elygate (managed gateway).
//!
//! The trait is generic so other control planes (signed policy files, custom
//! gateways) can plug in without changing runtime/provider code.

use anyhow::{bail, Result};
use cnx_protocol::{
    AuditEnvelope, DeploymentMode, DeploymentPolicy, GatewayModelEntry, PolicyFailureKind,
    SignedPolicyEnvelope,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION};
use reqwest::{Client, Method, StatusCode};
use serde::Deserialize;
use std::fmt;
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlPlaneError {
    NotSupported,
    Unauthorized,
    Forbidden,
    GatewayUnavailable(String),
    Protocol(String),
    InvalidResponse(String),
}

impl fmt::Display for ControlPlaneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSupported => write!(f, "control plane does not support this operation"),
            Self::Unauthorized => write!(f, "control plane authentication failed"),
            Self::Forbidden => write!(f, "control plane denied the request"),
            Self::GatewayUnavailable(msg) => write!(f, "control plane unavailable: {msg}"),
            Self::Protocol(msg) => write!(f, "control plane protocol error: {msg}"),
            Self::InvalidResponse(msg) => {
                write!(f, "control plane returned an invalid response: {msg}")
            }
        }
    }
}

impl std::error::Error for ControlPlaneError {}

pub type ControlPlaneResult<T> = Result<T, ControlPlaneError>;

pub trait ControlPlaneAdapter: Send + Sync {
    fn kind(&self) -> &'static str;

    fn gateway_base_url(&self) -> Option<String> {
        None
    }

    fn mcp_url(&self) -> Option<String> {
        None
    }

    fn fetch_models(&self) -> BoxFuture<'_, ControlPlaneResult<Vec<GatewayModelEntry>>> {
        async { Err(ControlPlaneError::NotSupported) }.boxed()
    }

    fn fetch_policy(&self) -> BoxFuture<'_, ControlPlaneResult<SignedPolicyEnvelope>> {
        async { Err(ControlPlaneError::NotSupported) }.boxed()
    }

    fn report_audit(&self, _envelope: AuditEnvelope) -> BoxFuture<'_, ControlPlaneResult<()>> {
        async { Err(ControlPlaneError::NotSupported) }.boxed()
    }
}

pub struct StandaloneAdapter;

impl ControlPlaneAdapter for StandaloneAdapter {
    fn kind(&self) -> &'static str {
        "standalone"
    }

    fn report_audit(&self, _envelope: AuditEnvelope) -> BoxFuture<'_, ControlPlaneResult<()>> {
        async { Ok(()) }.boxed()
    }

    fn fetch_policy(&self) -> BoxFuture<'_, ControlPlaneResult<SignedPolicyEnvelope>> {
        async {
            Ok(SignedPolicyEnvelope {
                policy: DeploymentPolicy::standalone(),
                ..SignedPolicyEnvelope::default()
            })
        }
        .boxed()
    }
}

pub struct ElygateAdapter {
    base_url: String,
    mcp_url: String,
    policy_url: String,
    audit_url: String,
    bearer_token: Option<String>,
    extra_headers: HeaderMap,
    client: Client,
}

impl ElygateAdapter {
    pub fn new(base_url: impl Into<String>) -> Self {
        let base = base_url.into().trim_end_matches('/').to_string();
        Self {
            base_url: base,
            mcp_url: String::new(),
            policy_url: String::new(),
            audit_url: String::new(),
            bearer_token: None,
            extra_headers: HeaderMap::new(),
            client: Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_else(|_| Client::new()),
        }
    }

    pub fn with_bearer_token(mut self, token: impl Into<String>) -> Self {
        let token = token.into();
        self.bearer_token = (!token.trim().is_empty()).then_some(token);
        self
    }

    pub fn with_mcp_url(mut self, url: impl Into<String>) -> Self {
        self.mcp_url = url.into();
        self
    }

    pub fn with_policy_url(mut self, url: impl Into<String>) -> Self {
        self.policy_url = url.into();
        self
    }

    pub fn with_audit_url(mut self, url: impl Into<String>) -> Self {
        self.audit_url = url.into();
        self
    }

    pub fn with_client(mut self, client: Client) -> Self {
        self.client = client;
        self
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        if let (Ok(name), Ok(value)) = (
            reqwest::header::HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            self.extra_headers.insert(name, value);
        }
        self
    }

    pub fn from_policy(policy: &DeploymentPolicy) -> Self {
        let mut adapter = Self::new(policy.gateway.base_url.clone())
            .with_mcp_url(policy.gateway.mcp_url.clone())
            .with_audit_url(policy.gateway.audit_url.clone());
        if !policy.gateway.policy_url.is_empty() {
            adapter = adapter.with_policy_url(policy.gateway.policy_url.clone());
        }
        adapter
    }

    fn models_url(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        if base.ends_with("/v1") {
            format!("{base}/models")
        } else {
            format!("{base}/v1/models")
        }
    }

    fn policy_endpoint(&self) -> String {
        if !self.policy_url.is_empty() {
            return self.policy_url.trim().to_string();
        }
        format!("{}/api/agent/policy", self.base_url.trim_end_matches('/'))
    }

    fn audit_endpoint(&self) -> String {
        if !self.audit_url.is_empty() {
            return self.audit_url.trim().to_string();
        }
        format!("{}/api/audit/events", self.base_url.trim_end_matches('/'))
    }

    fn request(&self, method: Method, url: &str) -> reqwest::RequestBuilder {
        let mut builder = self.client.request(method, url);
        if let Some(token) = &self.bearer_token {
            builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
        }
        for name in self.extra_headers.keys() {
            if let Some(value) = self.extra_headers.get(name) {
                builder = builder.header(name, value);
            }
        }
        builder
    }

    async fn send_json<T: for<'de> Deserialize<'de>>(
        &self,
        method: Method,
        url: &str,
        body: Option<&serde_json::Value>,
        idempotency_key: Option<&str>,
    ) -> ControlPlaneResult<T> {
        let mut builder = self.request(method, url);
        if let Some(key) = idempotency_key {
            builder = builder.header(HeaderName::from_static("idempotency-key"), key);
        }
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let response = builder
            .send()
            .await
            .map_err(|err| ControlPlaneError::GatewayUnavailable(err.to_string()))?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(ControlPlaneError::Unauthorized);
        }
        if status == StatusCode::FORBIDDEN {
            return Err(ControlPlaneError::Forbidden);
        }
        if !status.is_success() {
            return Err(ControlPlaneError::InvalidResponse(format!(
                "HTTP {} from {url}",
                status.as_u16()
            )));
        }
        response
            .json::<T>()
            .await
            .map_err(|err| ControlPlaneError::InvalidResponse(err.to_string()))
    }
}

#[derive(Debug, Deserialize)]
struct ModelsEnvelope {
    #[serde(default)]
    data: Vec<GatewayModelEntry>,
    #[serde(default)]
    models: Vec<GatewayModelEntry>,
}

impl ControlPlaneAdapter for ElygateAdapter {
    fn kind(&self) -> &'static str {
        "elygate"
    }

    fn gateway_base_url(&self) -> Option<String> {
        (!self.base_url.trim().is_empty()).then(|| self.base_url.clone())
    }

    fn mcp_url(&self) -> Option<String> {
        (!self.mcp_url.trim().is_empty()).then(|| self.mcp_url.clone())
    }

    fn fetch_models(&self) -> BoxFuture<'_, ControlPlaneResult<Vec<GatewayModelEntry>>> {
        async move {
            if self.base_url.trim().is_empty() {
                return Err(ControlPlaneError::Protocol(
                    "gateway base_url is empty".into(),
                ));
            }
            let url = self.models_url();
            let raw: serde_json::Value = self
                .send_json::<serde_json::Value>(Method::GET, &url, None, None)
                .await?;
            let entries = if raw.is_array() {
                serde_json::from_value::<Vec<GatewayModelEntry>>(raw)
            } else {
                serde_json::from_value::<ModelsEnvelope>(raw).map(|env| {
                    if env.data.is_empty() {
                        env.models
                    } else {
                        env.data
                    }
                })
            }
            .map_err(|err| ControlPlaneError::InvalidResponse(err.to_string()))?;
            Ok(entries
                .into_iter()
                .filter(|entry| !entry.id.trim().is_empty())
                .collect())
        }
        .boxed()
    }

    fn fetch_policy(&self) -> BoxFuture<'_, ControlPlaneResult<SignedPolicyEnvelope>> {
        async move {
            if self.base_url.trim().is_empty() {
                return Err(ControlPlaneError::Protocol(
                    "gateway base_url is empty".into(),
                ));
            }
            let url = self.policy_endpoint();
            let raw: serde_json::Value = self
                .send_json::<serde_json::Value>(Method::GET, &url, None, None)
                .await?;
            if raw.get("policy").is_some() {
                serde_json::from_value::<SignedPolicyEnvelope>(raw)
                    .map_err(|err| ControlPlaneError::InvalidResponse(err.to_string()))
            } else {
                let policy = serde_json::from_value::<DeploymentPolicy>(raw)
                    .map_err(|err| ControlPlaneError::InvalidResponse(err.to_string()))?;
                Ok(SignedPolicyEnvelope {
                    policy,
                    ..SignedPolicyEnvelope::default()
                })
            }
        }
        .boxed()
    }

    fn report_audit(&self, envelope: AuditEnvelope) -> BoxFuture<'_, ControlPlaneResult<()>> {
        async move {
            if self.base_url.trim().is_empty() && self.audit_url.trim().is_empty() {
                return Err(ControlPlaneError::Protocol(
                    "neither gateway base_url nor audit_url is configured".into(),
                ));
            }
            let url = self.audit_endpoint();
            let mut builder = self.request(Method::POST, &url).json(&envelope);
            if !envelope.id.is_empty() {
                builder = builder.header(HeaderName::from_static("idempotency-key"), &envelope.id);
            }
            let response = builder
                .send()
                .await
                .map_err(|err| ControlPlaneError::GatewayUnavailable(err.to_string()))?;
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED {
                return Err(ControlPlaneError::Unauthorized);
            }
            if status == StatusCode::FORBIDDEN {
                return Err(ControlPlaneError::Forbidden);
            }
            if !status.is_success() {
                return Err(ControlPlaneError::InvalidResponse(format!(
                    "HTTP {} from {url}",
                    status.as_u16()
                )));
            }
            Ok(())
        }
        .boxed()
    }
}

#[derive(Debug, Clone)]
pub struct ActiveGatewayGate {
    pub policy: DeploymentPolicy,
    pub locked: bool,
    pub locked_reason: Option<PolicyFailureKind>,
    pub offline_grace: bool,
    pub gateway_token: Option<String>,
}

static ACTIVE_GATEWAY_GATE: OnceLock<RwLock<Option<ActiveGatewayGate>>> = OnceLock::new();

fn gate_slot() -> &'static RwLock<Option<ActiveGatewayGate>> {
    ACTIVE_GATEWAY_GATE.get_or_init(|| RwLock::new(None))
}

pub fn set_active_gateway_policy(gate: ActiveGatewayGate) {
    *gate_slot().write().unwrap() = Some(gate);
}

pub fn clear_active_gateway_policy() {
    *gate_slot().write().unwrap() = None;
}

pub fn active_gateway_policy() -> Option<ActiveGatewayGate> {
    gate_slot().read().unwrap().clone()
}

/// Applies the managed deployment policy to an LLM request: fail-closed lock
/// checks, model allowlist, gateway endpoint routing, and trace headers.
fn check_gate_freshness(gate: &ActiveGatewayGate) -> Result<()> {
    if gate.locked {
        bail!(
            "managed deployment policy is locked ({})",
            gate.locked_reason
                .map(|kind| format!("{kind:?}"))
                .unwrap_or_else(|| "unknown".into())
        );
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let expired = gate.policy.policy_expired_at(now_ms);
    if expired {
        if gate.policy.offline_grace_exceeded_at(now_ms) {
            bail!("managed deployment policy expired and offline grace is exhausted");
        }
        if !gate.policy.high_risk_offline_allowed_at(now_ms) {
            bail!("managed deployment policy is in offline grace; outbound model calls are denied");
        }
    }
    if gate.offline_grace && !gate.policy.lifecycle.allow_high_risk_offline && !expired {
        bail!("managed deployment policy is in offline grace; outbound model calls are denied");
    }
    Ok(())
}

pub fn apply_active_gateway_endpoint(
    api_base: &str,
    api_key: Option<&str>,
) -> Result<(String, Option<String>)> {
    let Some(gate) = active_gateway_policy() else {
        return Ok((api_base.to_string(), api_key.map(str::to_string)));
    };
    check_gate_freshness(&gate)?;
    if gate.policy.mode == DeploymentMode::ManagedGateway {
        let base = gate.policy.gateway.base_url.trim();
        if base.is_empty() {
            bail!("managed deployment policy has no gateway base_url");
        }
        let key = gate
            .gateway_token
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| api_key.map(str::to_string));
        return Ok((base.trim_end_matches('/').to_string(), key));
    }
    Ok((api_base.to_string(), api_key.map(str::to_string)))
}

pub fn apply_active_gateway_policy(
    config: &cnx_protocol::ModelConfig,
) -> Result<(cnx_protocol::ModelConfig, Vec<(String, String)>)> {
    let Some(gate) = active_gateway_policy() else {
        return Ok((config.clone(), Vec::new()));
    };
    check_gate_freshness(&gate)?;
    if !gate.policy.model_allowed(&config.model) {
        bail!(
            "model '{}' is not allowed by deployment policy version {}",
            config.model,
            gate.policy.policy_version
        );
    }
    let mut effective = config.clone();
    let mut headers = vec![
        (
            "x-cnx-policy-version".to_string(),
            gate.policy.policy_version.clone(),
        ),
        ("x-cnx-protocol".to_string(), "agent-policy/v1".to_string()),
    ];
    if !gate.policy.tenant_id.trim().is_empty() {
        headers.push(("x-cnx-tenant-id".to_string(), gate.policy.tenant_id.clone()));
    }
    if !gate.policy.device_id.trim().is_empty() {
        headers.push(("x-cnx-device-id".to_string(), gate.policy.device_id.clone()));
    }
    if gate.policy.mode == DeploymentMode::ManagedGateway {
        let base = gate.policy.gateway.base_url.trim();
        if base.is_empty() {
            bail!("managed deployment policy has no gateway base_url");
        }
        effective.api_base = Some(base.trim_end_matches('/').to_string());
        if let Some(token) = gate
            .gateway_token
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            effective.api_key = Some(token.to_string());
        }
        if !gate.policy.gateway.mcp_url.trim().is_empty() {
            headers.push((
                "x-cnx-mcp-url".to_string(),
                gate.policy.gateway.mcp_url.clone(),
            ));
        }
    }
    Ok((effective, headers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_adapter_returns_standalone_policy() {
        let adapter = StandaloneAdapter;
        assert_eq!(adapter.kind(), "standalone");
        let envelope = futures::executor::block_on(adapter.fetch_policy()).unwrap();
        assert_eq!(
            envelope.policy.mode,
            cnx_protocol::DeploymentMode::Standalone
        );
        assert!(!envelope.policy.managed);
        let models = futures::executor::block_on(adapter.fetch_models());
        assert_eq!(models, Err(ControlPlaneError::NotSupported));
    }

    #[test]
    fn elygate_urls_avoid_duplicate_v1() {
        let adapter = ElygateAdapter::new("https://gateway.example.com/v1/");
        assert_eq!(
            adapter.models_url(),
            "https://gateway.example.com/v1/models"
        );
        let adapter = ElygateAdapter::new("https://gateway.example.com");
        assert_eq!(
            adapter.models_url(),
            "https://gateway.example.com/v1/models"
        );
        assert_eq!(
            adapter.policy_endpoint(),
            "https://gateway.example.com/api/agent/policy"
        );
        assert_eq!(
            adapter.audit_endpoint(),
            "https://gateway.example.com/api/audit/events"
        );
    }
}
