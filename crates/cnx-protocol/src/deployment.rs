//! Deployment profiles, managed-gateway policy contracts, and pure egress policy.
//!
//! This module is intentionally IO-free: every network/runtime layer shares these
//! types and decision functions so a managed profile cannot be weakened by a
//! feature build or a different transport implementation.

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const DEPLOYMENT_POLICY_SCHEMA_VERSION: u32 = 1;
pub const CONTROL_PLANE_PROTOCOL_VERSION: &str = "agent-policy/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentMode {
    #[default]
    Standalone,
    ManagedGateway,
    OfflineBundle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkMode {
    #[default]
    Standard,
    Intranet,
    AirGapped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointTrust {
    /// Explicitly configured by the user/administrator (model gateway, KB source,
    /// update endpoint, or a user-supplied local server).
    #[default]
    TrustedConfig,
    /// URL originating from model output, fetched documents, or untrusted content.
    UntrustedModel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpZone {
    Loopback,
    Private,
    Cgnat,
    LinkLocal,
    UniqueLocal,
    Public,
    Forbidden,
}

impl IpZone {
    pub const fn is_internal(self) -> bool {
        matches!(
            self,
            Self::Loopback | Self::Private | Self::Cgnat | Self::LinkLocal | Self::UniqueLocal
        )
    }

    pub const fn is_public(self) -> bool {
        matches!(self, Self::Public)
    }
}

fn classify_v4(ip: Ipv4Addr) -> IpZone {
    let o = ip.octets();
    if ip.is_loopback() {
        return IpZone::Loopback;
    }
    if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
        return IpZone::Forbidden;
    }
    if ip.is_private() {
        return IpZone::Private;
    }
    if ip.is_link_local() {
        return IpZone::LinkLocal;
    }
    if o[0] == 100 && (o[1] & 0b1100_0000) == 64 {
        return IpZone::Cgnat;
    }
    if o[0] == 0
        || (o[0] == 198 && matches!(o[1], 18 | 19))
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240
    {
        return IpZone::Forbidden;
    }
    IpZone::Public
}

fn classify_v6(ip: Ipv6Addr) -> IpZone {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return classify_v4(v4);
    }
    let seg = ip.segments();
    if ip.is_loopback() {
        return IpZone::Loopback;
    }
    if ip.is_unspecified() || ip.is_multicast() {
        return IpZone::Forbidden;
    }
    if (seg[0] & 0xfe00) == 0xfc00 {
        return IpZone::UniqueLocal;
    }
    if (seg[0] & 0xffc0) == 0xfe80 {
        return IpZone::LinkLocal;
    }
    if (seg[0] == 0x2001 && seg[1] == 0x0db8) || (seg[0] & 0xffc0) == 0xfec0 {
        return IpZone::Forbidden;
    }
    IpZone::Public
}

pub fn classify_ip(ip: IpAddr) -> IpZone {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => classify_v6(v6),
    }
}

pub fn parse_cidr(raw: &str) -> Option<(IpAddr, u8)> {
    let (addr_raw, bits_raw) = raw.trim().split_once('/')?;
    let addr: IpAddr = addr_raw.trim().parse().ok()?;
    let bits: u8 = bits_raw.trim().parse().ok()?;
    let max = match addr {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    };
    (bits <= max).then_some((addr, bits))
}

fn ip_in_cidr(ip: IpAddr, base: IpAddr, bits: u8) -> bool {
    let normalized = match (ip, base) {
        (IpAddr::V6(v6), IpAddr::V4(_)) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => return false,
        },
        _ => ip,
    };
    match (normalized, base) {
        (IpAddr::V4(ip), IpAddr::V4(base)) => {
            let mask = if bits == 0 {
                0
            } else {
                u32::MAX << (32 - bits)
            };
            (u32::from(ip) & mask) == (u32::from(base) & mask)
        }
        (IpAddr::V6(ip), IpAddr::V6(base)) => {
            let mask = if bits == 0 {
                0
            } else {
                u128::MAX << (128 - bits)
            };
            (u128::from(ip) & mask) == (u128::from(base) & mask)
        }
        _ => false,
    }
}

pub fn ip_matches_any_cidr(ip: IpAddr, cidrs: &[String]) -> bool {
    cidrs
        .iter()
        .any(|raw| parse_cidr(raw).is_some_and(|(base, bits)| ip_in_cidr(ip, base, bits)))
}

/// Normalizes a host/authority string: lowercase, trims trailing dot, drops
/// scheme/path/userinfo and port, and unwraps IPv6 brackets.
pub fn normalize_host(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let mut s = if let Some((_, rest)) = trimmed.split_once("://") {
        rest.to_string()
    } else {
        trimmed
    };
    if let Some((before_path, _)) = s.split_once('/') {
        let owned = before_path.to_string();
        s = owned;
    }
    if let Some((_, after_at)) = s.rsplit_once('@') {
        let owned = after_at.to_string();
        s = owned;
    }
    if s.starts_with('[') {
        if let Some(end) = s.find(']') {
            return s[1..end].trim_end_matches('.').to_string();
        }
    }
    if let Some((host, port)) = s.rsplit_once(':') {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            s = host.to_string();
        }
    }
    s.trim_end_matches('.').to_string()
}

/// Host rule matching. `*` matches any host; `*.example.com` matches strict
/// subdomains only (`a.example.com`, not `example.com`); everything else is an
/// exact normalized host match.
pub fn host_matches_rule(host: &str, rule: &str) -> bool {
    let host = normalize_host(host);
    let rule = normalize_host(rule);
    if host.is_empty() || rule.is_empty() {
        return false;
    }
    if rule == "*" {
        return true;
    }
    if let Some(suffix) = rule.strip_prefix("*.") {
        return host.len() > suffix.len() + 1
            && host.ends_with(suffix)
            && host.as_bytes()[host.len() - suffix.len() - 1] == b'.';
    }
    host == rule
}

pub fn host_matches_any(host: &str, rules: &[String]) -> bool {
    rules.iter().any(|rule| host_matches_rule(host, rule))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkPolicy {
    pub mode: NetworkMode,
    pub allow_loopback: bool,
    pub allow_public_endpoints: bool,
    pub restrict_to_allow_hosts: bool,
    pub allow_hosts: Vec<String>,
    pub allow_cidrs: Vec<String>,
}

impl Default for NetworkPolicy {
    fn default() -> Self {
        Self {
            mode: NetworkMode::Standard,
            allow_loopback: true,
            allow_public_endpoints: true,
            restrict_to_allow_hosts: false,
            allow_hosts: Vec::new(),
            allow_cidrs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressEvaluation {
    pub allowed: bool,
    pub reason: String,
    pub matched_host_rule: Option<String>,
    pub allowed_ips: Vec<IpAddr>,
    pub rejected_public_ips: Vec<IpAddr>,
}

impl EgressEvaluation {
    fn deny(reason: impl Into<String>, matched_host_rule: Option<String>) -> Self {
        Self {
            allowed: false,
            reason: reason.into(),
            matched_host_rule,
            allowed_ips: Vec::new(),
            rejected_public_ips: Vec::new(),
        }
    }
}

impl NetworkPolicy {
    /// Host-only check for transports where DNS happens at a trusted proxy, or
    /// before resolution. IP-level checks still happen once addresses are known.
    pub fn evaluate_host(&self, host: &str, trust: EndpointTrust) -> EgressEvaluation {
        let normalized = normalize_host(host);
        if normalized.is_empty() {
            return EgressEvaluation::deny("host is empty", None);
        }
        let matched = self
            .allow_hosts
            .iter()
            .find(|rule| host_matches_rule(&normalized, rule))
            .cloned();
        let is_loopback_name = normalized == "localhost" || normalized.ends_with(".localhost");
        let restricted = self.restrict_to_allow_hosts || self.mode != NetworkMode::Standard;
        if is_loopback_name && self.allow_loopback && !self.restrict_to_allow_hosts {
            return EgressEvaluation {
                allowed: true,
                reason: "loopback host allowed".into(),
                matched_host_rule: matched,
                allowed_ips: Vec::new(),
                rejected_public_ips: Vec::new(),
            };
        }
        if restricted && matched.is_none() {
            return EgressEvaluation::deny("host is not in allow_hosts", matched);
        }
        if trust == EndpointTrust::UntrustedModel && matched.is_none() {
            let forbidden_suffix = normalized == "metadata.google.internal"
                || normalized.ends_with(".internal")
                || normalized.ends_with(".local");
            if forbidden_suffix {
                return EgressEvaluation::deny(
                    "untrusted model URL targets an internal hostname",
                    matched,
                );
            }
        }
        EgressEvaluation {
            allowed: true,
            reason: "host allowed".into(),
            matched_host_rule: matched,
            allowed_ips: Vec::new(),
            rejected_public_ips: Vec::new(),
        }
    }

    /// Evaluates the system-DNS result for `host` and returns only the addresses
    /// that may be used for the connection. Callers must pin the returned IPs.
    pub fn evaluate_resolved(
        &self,
        host: &str,
        resolved: &[IpAddr],
        trust: EndpointTrust,
    ) -> EgressEvaluation {
        let normalized = normalize_host(host);
        if normalized.is_empty() {
            return EgressEvaluation::deny("host is empty", None);
        }
        let matched = self
            .allow_hosts
            .iter()
            .find(|rule| host_matches_rule(&normalized, rule))
            .cloned();
        let restricted = self.restrict_to_allow_hosts || self.mode != NetworkMode::Standard;
        let loopback_host = normalized == "localhost" || normalized.ends_with(".localhost");
        if restricted && matched.is_none() && !(loopback_host && self.allow_loopback) {
            return EgressEvaluation::deny("host is not in allow_hosts", matched);
        }
        if resolved.is_empty() {
            return EgressEvaluation::deny("DNS returned no addresses", matched);
        }

        let mut allowed_ips = Vec::new();
        let mut rejected_public_ips = Vec::new();
        let mut last_reason = String::from("no resolved address is allowed");
        for ip in resolved {
            let zone = classify_ip(*ip);
            let allowed = self.ip_allowed(
                *ip,
                zone,
                &normalized,
                matched.is_some(),
                loopback_host,
                trust,
            );
            if allowed {
                allowed_ips.push(*ip);
            } else if zone.is_public() {
                rejected_public_ips.push(*ip);
            }
            if !allowed {
                last_reason = self.ip_rejection_reason(zone, trust).to_string();
            }
        }
        if allowed_ips.is_empty() {
            let mut out = EgressEvaluation::deny(last_reason, matched);
            out.rejected_public_ips = rejected_public_ips;
            return out;
        }
        EgressEvaluation {
            allowed: true,
            reason: "resolved addresses allowed".into(),
            matched_host_rule: matched,
            allowed_ips,
            rejected_public_ips,
        }
    }

    fn ip_rejection_reason(&self, zone: IpZone, trust: EndpointTrust) -> &'static str {
        match zone {
            IpZone::Forbidden => "resolved address is in a forbidden special-use range",
            IpZone::Public if self.mode == NetworkMode::AirGapped => {
                "public endpoints are blocked in air-gapped mode"
            }
            IpZone::Public if !self.allow_public_endpoints => {
                "public endpoints are blocked by network policy"
            }
            IpZone::Public
                if trust == EndpointTrust::UntrustedModel && self.mode == NetworkMode::Standard =>
            {
                "untrusted URL cannot reach non-public addresses"
            }
            IpZone::Loopback if !self.allow_loopback => "loopback addresses are blocked",
            _ => "resolved address is not allowed by network policy",
        }
    }

    fn ip_allowed(
        &self,
        ip: IpAddr,
        zone: IpZone,
        host: &str,
        host_allowlisted: bool,
        loopback_host: bool,
        trust: EndpointTrust,
    ) -> bool {
        if zone == IpZone::Forbidden {
            return false;
        }
        let explicit_cidr = ip_matches_any_cidr(ip, &self.allow_cidrs);
        match self.mode {
            NetworkMode::Standard => match zone {
                IpZone::Loopback => {
                    self.allow_loopback
                        && (trust == EndpointTrust::TrustedConfig
                            || loopback_host
                            || host_allowlisted)
                }
                IpZone::Private | IpZone::Cgnat | IpZone::LinkLocal | IpZone::UniqueLocal => {
                    trust == EndpointTrust::TrustedConfig
                        && (host_allowlisted || explicit_cidr || loopback_host)
                }
                IpZone::Public => {
                    self.allow_public_endpoints || (host_allowlisted && self.allow_public_endpoints)
                }
                IpZone::Forbidden => false,
            },
            NetworkMode::Intranet | NetworkMode::AirGapped => {
                if zone == IpZone::Public {
                    if self.mode == NetworkMode::AirGapped || !self.allow_public_endpoints {
                        return false;
                    }
                    return host_allowlisted && trust == EndpointTrust::TrustedConfig;
                }
                if zone == IpZone::Loopback {
                    return self.allow_loopback;
                }
                if zone == IpZone::LinkLocal && !explicit_cidr {
                    return false;
                }
                let internal_ok = if self.allow_cidrs.is_empty() {
                    matches!(zone, IpZone::Private | IpZone::Cgnat | IpZone::UniqueLocal)
                } else {
                    explicit_cidr
                };
                if !internal_ok {
                    return false;
                }
                if host_allowlisted || (loopback_host && self.allow_loopback) {
                    return true;
                }
                // An explicitly configured CIDR is an administrator statement of
                // intent; still require the host to be allowlisted unless the host
                // itself is an IP literal in that CIDR.
                host.parse::<IpAddr>().is_ok() && explicit_cidr
            }
        }
    }
}

pub const fn host_matches_wildcard_semantics() -> &'static str {
    "exact host, or *.suffix strict subdomain"
}

// Mark unused import as used on all targets (IPv6 parser helper for tests).
#[allow(dead_code)]
fn _ipv6_roundtrip(ip: Ipv6Addr) -> [u16; 8] {
    ip.segments()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    #[default]
    PublicGithub,
    InternalServer,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManagedGatewayConfig {
    pub base_url: String,
    pub mcp_url: String,
    pub policy_url: String,
    pub audit_url: String,
    pub auth_mode: String,
    pub ca_pem: Option<String>,
    pub allow_public_providers: bool,
    pub allow_public_updates: bool,
    pub allow_public_marketplace: bool,
    pub allow_telemetry: bool,
    pub request_timeout_secs: u64,
}

impl Default for ManagedGatewayConfig {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            mcp_url: String::new(),
            policy_url: String::new(),
            audit_url: String::new(),
            auth_mode: "bearer".into(),
            ca_pem: None,
            allow_public_providers: false,
            allow_public_updates: false,
            allow_public_marketplace: false,
            allow_telemetry: false,
            request_timeout_secs: 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPolicy {
    pub allow_direct_public: bool,
    pub allow_local_models: bool,
    pub allowlist: Vec<String>,
}

impl Default for ModelPolicy {
    fn default() -> Self {
        Self {
            allow_direct_public: true,
            allow_local_models: true,
            allowlist: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpPolicy {
    pub allow_remote_mcp: bool,
    pub allow_local_mcp: bool,
    pub allowlist: Vec<String>,
    pub tool_allowlist: Vec<String>,
    pub denied_argument_substrings: Vec<String>,
    pub require_schema_pin: bool,
    pub result_dlp: bool,
    pub max_approval_ttl_secs: u64,
}

impl Default for McpPolicy {
    fn default() -> Self {
        Self {
            allow_remote_mcp: true,
            allow_local_mcp: true,
            allowlist: Vec::new(),
            tool_allowlist: Vec::new(),
            denied_argument_substrings: Vec::new(),
            require_schema_pin: true,
            result_dlp: true,
            max_approval_ttl_secs: 900,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityPolicy {
    pub force_dlp: bool,
    pub allow_user_disable_dlp: bool,
    pub require_approval_for_high_risk: bool,
    pub sandbox_profile: String,
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            force_dlp: false,
            allow_user_disable_dlp: true,
            require_approval_for_high_risk: true,
            sandbox_profile: "balanced".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LifecyclePolicy {
    pub update_channel: UpdateChannel,
    pub update_base_url: String,
    pub offline_cache_allowed: bool,
    pub allow_high_risk_offline: bool,
}

impl Default for LifecyclePolicy {
    fn default() -> Self {
        Self {
            update_channel: UpdateChannel::PublicGithub,
            update_base_url: String::new(),
            offline_cache_allowed: true,
            allow_high_risk_offline: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeploymentPolicy {
    pub schema_version: u32,
    pub mode: DeploymentMode,
    pub managed: bool,
    pub profile_id: String,
    pub tenant_id: String,
    pub device_id: String,
    pub policy_version: String,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    pub offline_grace_seconds: u64,
    pub gateway: ManagedGatewayConfig,
    pub network: NetworkPolicy,
    pub models: ModelPolicy,
    pub mcp: McpPolicy,
    pub security: SecurityPolicy,
    pub lifecycle: LifecyclePolicy,
    pub locked_fields: Vec<String>,
}

impl Default for DeploymentPolicy {
    fn default() -> Self {
        Self::standalone()
    }
}

impl DeploymentPolicy {
    pub fn standalone() -> Self {
        Self {
            schema_version: DEPLOYMENT_POLICY_SCHEMA_VERSION,
            mode: DeploymentMode::Standalone,
            managed: false,
            profile_id: "personal".into(),
            tenant_id: String::new(),
            device_id: String::new(),
            policy_version: "standalone".into(),
            issued_at_ms: 0,
            expires_at_ms: 0,
            offline_grace_seconds: 0,
            gateway: ManagedGatewayConfig::default(),
            network: NetworkPolicy::default(),
            models: ModelPolicy::default(),
            mcp: McpPolicy::default(),
            security: SecurityPolicy::default(),
            lifecycle: LifecyclePolicy::default(),
            locked_fields: Vec::new(),
        }
    }

    pub fn managed_preset(
        mode: NetworkMode,
        gateway_base_url: impl Into<String>,
        policy_version: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: DEPLOYMENT_POLICY_SCHEMA_VERSION,
            mode: DeploymentMode::ManagedGateway,
            managed: true,
            profile_id: "enterprise".into(),
            tenant_id: String::new(),
            device_id: String::new(),
            policy_version: policy_version.into(),
            issued_at_ms: 0,
            expires_at_ms: 0,
            offline_grace_seconds: 86400,
            gateway: ManagedGatewayConfig {
                base_url: gateway_base_url.into(),
                allow_public_providers: false,
                ..ManagedGatewayConfig::default()
            },
            network: NetworkPolicy {
                mode,
                allow_public_endpoints: false,
                restrict_to_allow_hosts: true,
                ..NetworkPolicy::default()
            },
            models: ModelPolicy {
                allow_direct_public: false,
                allow_local_models: false,
                allowlist: Vec::new(),
            },
            mcp: McpPolicy {
                allow_remote_mcp: true,
                allow_local_mcp: true,
                max_approval_ttl_secs: 900,
                ..McpPolicy::default()
            },
            security: SecurityPolicy {
                force_dlp: true,
                allow_user_disable_dlp: false,
                require_approval_for_high_risk: true,
                sandbox_profile: "strict".into(),
            },
            lifecycle: LifecyclePolicy {
                update_channel: UpdateChannel::InternalServer,
                offline_cache_allowed: true,
                allow_high_risk_offline: false,
                ..LifecyclePolicy::default()
            },
            locked_fields: vec![
                "network".into(),
                "models".into(),
                "gateway".into(),
                "security".into(),
            ],
        }
    }

    pub fn is_field_locked(&self, field: &str) -> bool {
        self.managed
            && self
                .locked_fields
                .iter()
                .any(|locked| locked == field || locked == "*")
    }

    pub fn model_allowed(&self, model: &str) -> bool {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.models.allowlist.is_empty() {
            return true;
        }
        self.models
            .allowlist
            .iter()
            .any(|allowed| allowed == "*" || allowed.eq_ignore_ascii_case(trimmed))
    }

    pub fn policy_expired_at(&self, now_ms: i64) -> bool {
        self.expires_at_ms > 0 && now_ms > self.expires_at_ms
    }

    pub fn offline_grace_exceeded_at(&self, now_ms: i64) -> bool {
        if !self.policy_expired_at(now_ms) {
            return false;
        }
        let grace_ms = (self.offline_grace_seconds as i64).saturating_mul(1000);
        now_ms > self.expires_at_ms.saturating_add(grace_ms)
    }

    pub fn high_risk_offline_allowed_at(&self, now_ms: i64) -> bool {
        self.lifecycle.allow_high_risk_offline && !self.offline_grace_exceeded_at(now_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignedPolicyEnvelope {
    pub schema_version: u32,
    pub key_id: String,
    pub issued_at_ms: i64,
    pub signature: Option<String>,
    pub policy: DeploymentPolicy,
}

impl Default for SignedPolicyEnvelope {
    fn default() -> Self {
        Self {
            schema_version: DEPLOYMENT_POLICY_SCHEMA_VERSION,
            key_id: String::new(),
            issued_at_ms: 0,
            signature: None,
            policy: DeploymentPolicy::standalone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GatewayModelEntry {
    pub id: String,
    pub owned_by: String,
    pub supports_tools: bool,
    pub supports_vision: bool,
    pub context_window: Option<usize>,
    pub data_class: Option<String>,
    pub region: Option<String>,
    pub allowed: bool,
}

impl Default for GatewayModelEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            owned_by: String::new(),
            supports_tools: false,
            supports_vision: false,
            context_window: None,
            data_class: None,
            region: None,
            allowed: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditEnvelope {
    pub id: String,
    pub timestamp_ms: i64,
    pub event_type: String,
    pub policy_version: String,
    pub tenant_id: String,
    pub device_id: String,
    pub session_id: String,
    pub trace_id: String,
    pub tool_name: String,
    pub decision: String,
    pub args_summary: String,
    pub result_summary: String,
    pub prev_hash: String,
    pub entry_hash: String,
    pub signature: Option<String>,
    pub sequence: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyFailureKind {
    MissingPolicy,
    InvalidSignature,
    ExpiredPolicy,
    OfflineGraceExceeded,
    UnknownSchema,
    CapabilityMismatch,
    GatewayUnavailable,
    AuditOutboxFull,
    PolicyRollback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailClosedAction {
    Deny,
    AllowLocalReadOnly,
    DenyHighRiskOnly,
}

pub const fn fail_closed_action(kind: PolicyFailureKind) -> FailClosedAction {
    match kind {
        PolicyFailureKind::MissingPolicy
        | PolicyFailureKind::InvalidSignature
        | PolicyFailureKind::ExpiredPolicy
        | PolicyFailureKind::OfflineGraceExceeded
        | PolicyFailureKind::UnknownSchema
        | PolicyFailureKind::CapabilityMismatch
        | PolicyFailureKind::GatewayUnavailable
        | PolicyFailureKind::AuditOutboxFull
        | PolicyFailureKind::PolicyRollback => FailClosedAction::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_rule_matching_is_strict_for_wildcards() {
        assert!(host_matches_rule(
            "api.corp.example.com",
            "*.corp.example.com"
        ));
        assert!(host_matches_rule(
            "API.CORP.EXAMPLE.COM.",
            "*.corp.example.com"
        ));
        assert!(!host_matches_rule("corp.example.com", "*.corp.example.com"));
        assert!(!host_matches_rule(
            "evilcorp.example.com",
            "*.corp.example.com"
        ));
        assert!(host_matches_rule("corp.example.com", "corp.example.com"));
        assert!(host_matches_rule("anything", "*"));
        assert_eq!(
            normalize_host("https://user@Git.Corp.Example.com:8443/x"),
            "git.corp.example.com"
        );
        assert_eq!(normalize_host("[fe80::1]:443"), "fe80::1");
    }

    #[test]
    fn classifies_ipv4_ipv6_and_cidr_ranges() {
        assert_eq!(classify_ip("127.0.0.1".parse().unwrap()), IpZone::Loopback);
        assert_eq!(classify_ip("10.1.2.3".parse().unwrap()), IpZone::Private);
        assert_eq!(classify_ip("100.64.1.1".parse().unwrap()), IpZone::Cgnat);
        assert_eq!(
            classify_ip("169.254.169.254".parse().unwrap()),
            IpZone::LinkLocal
        );
        assert_eq!(classify_ip("8.8.8.8".parse().unwrap()), IpZone::Public);
        assert_eq!(classify_ip("::1".parse().unwrap()), IpZone::Loopback);
        assert_eq!(classify_ip("fd12::1".parse().unwrap()), IpZone::UniqueLocal);
        assert_eq!(
            classify_ip("::ffff:10.0.0.5".parse().unwrap()),
            IpZone::Private
        );
        assert_eq!(
            classify_ip("203.0.113.9".parse().unwrap()),
            IpZone::Forbidden
        );
        assert!(ip_matches_any_cidr(
            "10.9.8.7".parse().unwrap(),
            &["10.0.0.0/8".into()]
        ));
        assert!(!ip_matches_any_cidr(
            "11.0.0.1".parse().unwrap(),
            &["10.0.0.0/8".into()]
        ));
        assert!(parse_cidr("10.0.0.0/33").is_none());
    }

    #[test]
    fn intranet_policy_allows_declared_self_resolved_domain_only() {
        let policy = NetworkPolicy {
            mode: NetworkMode::Intranet,
            allow_public_endpoints: false,
            restrict_to_allow_hosts: true,
            allow_hosts: vec!["*.corp.example.com".into(), "git.company.com".into()],
            ..NetworkPolicy::default()
        };
        let allowed = policy.evaluate_resolved(
            "git.corp.example.com",
            &["10.20.3.4".parse().unwrap()],
            EndpointTrust::TrustedConfig,
        );
        assert!(allowed.allowed, "{}", allowed.reason);
        assert_eq!(
            allowed.allowed_ips,
            vec!["10.20.3.4".parse::<IpAddr>().unwrap()]
        );

        let split_dns_public = policy.evaluate_resolved(
            "git.corp.example.com",
            &["8.8.8.8".parse().unwrap()],
            EndpointTrust::TrustedConfig,
        );
        assert!(!split_dns_public.allowed);
        assert_eq!(split_dns_public.rejected_public_ips.len(), 1);

        let undeclared_private = policy.evaluate_resolved(
            "secret.other.example.com",
            &["10.0.0.8".parse().unwrap()],
            EndpointTrust::UntrustedModel,
        );
        assert!(!undeclared_private.allowed);

        let declared_private = policy.evaluate_resolved(
            "git.company.com",
            &["10.20.1.5".parse().unwrap()],
            EndpointTrust::UntrustedModel,
        );
        assert!(declared_private.allowed);
    }

    #[test]
    fn standard_untrusted_fetch_blocks_private_and_loopback() {
        let policy = NetworkPolicy::default();
        let private = policy.evaluate_resolved(
            "example.com",
            &["10.0.0.1".parse().unwrap()],
            EndpointTrust::UntrustedModel,
        );
        assert!(!private.allowed);
        let loopback = policy.evaluate_resolved(
            "127.0.0.1",
            &["127.0.0.1".parse().unwrap()],
            EndpointTrust::UntrustedModel,
        );
        assert!(!loopback.allowed);
        let public = policy.evaluate_resolved(
            "example.com",
            &["8.8.8.8".parse().unwrap()],
            EndpointTrust::UntrustedModel,
        );
        assert!(public.allowed);
        let local_model = policy.evaluate_resolved(
            "localhost",
            &["127.0.0.1".parse().unwrap()],
            EndpointTrust::TrustedConfig,
        );
        assert!(local_model.allowed);
    }

    #[test]
    fn airgapped_blocks_public_even_if_allow_public_flag_is_set() {
        let policy = NetworkPolicy {
            mode: NetworkMode::AirGapped,
            allow_public_endpoints: true,
            restrict_to_allow_hosts: true,
            allow_hosts: vec!["api.example.com".into()],
            ..NetworkPolicy::default()
        };
        assert!(
            !policy
                .evaluate_resolved(
                    "api.example.com",
                    &["8.8.8.8".parse().unwrap()],
                    EndpointTrust::TrustedConfig,
                )
                .allowed
        );
    }

    #[test]
    fn policy_locks_and_offline_grace_work() {
        let mut policy = DeploymentPolicy::managed_preset(
            NetworkMode::Intranet,
            "https://gateway.corp.example.com/v1",
            "v1",
        );
        policy.expires_at_ms = 1_000_000;
        policy.offline_grace_seconds = 60;
        assert!(policy.is_field_locked("network"));
        assert!(!policy.is_field_locked("lifecycle"));
        assert!(!policy.policy_expired_at(999_000));
        assert!(policy.policy_expired_at(1_000_001));
        assert!(policy.offline_grace_exceeded_at(1_061_000));
        assert!(!policy.high_risk_offline_allowed_at(1_060_000));
        assert_eq!(
            fail_closed_action(PolicyFailureKind::InvalidSignature),
            FailClosedAction::Deny
        );
        assert!(policy.model_allowed("qwen3-coder"));
        policy.models.allowlist = vec!["qwen3-coder".into()];
        assert!(policy.model_allowed("Qwen3-Coder"));
        assert!(!policy.model_allowed("gpt-5"));
    }
}
