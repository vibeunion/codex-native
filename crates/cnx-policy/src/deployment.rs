//! Managed policy verification, fail-closed enforcement state, and the local
//! policy-file adapter.

use base64::Engine as _;
use cnx_protocol::{
    DeploymentMode, DeploymentPolicy, FailClosedAction, PolicyFailureKind, SignedPolicyEnvelope,
    CONTROL_PLANE_PROTOCOL_VERSION, DEPLOYMENT_POLICY_SCHEMA_VERSION,
};
use cnx_providers::{ControlPlaneAdapter, ControlPlaneError, ControlPlaneResult};
use ed25519_dalek::{Signature, VerifyingKey};
use futures::future::BoxFuture;
use futures::FutureExt;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

pub fn policy_signing_bytes(policy: &DeploymentPolicy) -> Result<Vec<u8>, PolicyFailureKind> {
    let body = serde_json::to_vec(policy).map_err(|_| PolicyFailureKind::InvalidSignature)?;
    let mut out = Vec::with_capacity(CONTROL_PLANE_PROTOCOL_VERSION.len() + 1 + body.len());
    out.extend_from_slice(CONTROL_PLANE_PROTOCOL_VERSION.as_bytes());
    out.push(0);
    out.extend_from_slice(&body);
    Ok(out)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(raw: &str) -> Option<Vec<u8>> {
    if !raw.len().is_multiple_of(2) || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = Vec::with_capacity(raw.len() / 2);
    let bytes = raw.as_bytes();
    for pair in bytes.as_chunks::<2>().0 {
        let hi = (pair[0] as char).to_digit(16)? as u8;
        let lo = (pair[1] as char).to_digit(16)? as u8;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn decode_key_or_signature(raw: &str) -> Option<Vec<u8>> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix("ed25519:").unwrap_or(trimmed).trim();
    if !trimmed.is_empty()
        && trimmed.len().is_multiple_of(2)
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
    {
        if let Some(bytes) = hex_decode(trimmed) {
            return Some(bytes);
        }
    }
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(trimmed) {
        return Some(bytes);
    }
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed) {
        return Some(bytes);
    }
    hex_decode(trimmed)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrustedPolicyKey {
    pub key_id: String,
    pub public_key: String,
    #[serde(default)]
    pub not_before_ms: i64,
    #[serde(default)]
    pub not_after_ms: i64,
}

impl TrustedPolicyKey {
    pub fn new(key_id: impl Into<String>, public_key: impl Into<String>) -> Self {
        Self {
            key_id: key_id.into(),
            public_key: public_key.into(),
            not_before_ms: 0,
            not_after_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct PolicyTrustStore {
    #[serde(default)]
    pub keys: Vec<TrustedPolicyKey>,
}

impl PolicyTrustStore {
    pub fn new(keys: Vec<TrustedPolicyKey>) -> Self {
        Self { keys }
    }

    pub fn add_key(&mut self, key: TrustedPolicyKey) {
        self.keys.push(key);
    }

    /// Loads trusted policy keys from `CODEX_NATIVE_POLICY_PUBLIC_KEYS`, falling
    /// back to OEM compile-time / runtime `APP_POLICY_PUBLIC_KEYS`, e.g.
    /// `k1:<base64-key>,k2:<base64-key>`. A managed policy file without a
    /// matching trusted key fails closed as `InvalidSignature`.
    pub fn from_env() -> Self {
        let mut store = Self::default();
        let Some(raw) = std::env::var("CODEX_NATIVE_POLICY_PUBLIC_KEYS")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(cnx_protocol::AppIdentity::default_policy_public_keys)
        else {
            return store;
        };
        for entry in raw.split(',') {
            let entry = entry.trim();
            if entry.is_empty() {
                continue;
            }
            let parsed = entry
                .split_once(':')
                .or_else(|| entry.split_once('='))
                .map(|(key_id, key)| (key_id.trim(), key.trim()));
            if let Some((key_id, key)) = parsed {
                if !key_id.is_empty() && !key.is_empty() {
                    store.keys.push(TrustedPolicyKey::new(key_id, key));
                }
            } else if store.keys.is_empty() {
                store.keys.push(TrustedPolicyKey::new("default", entry));
            }
        }
        store
    }

    fn verify_envelope(
        &self,
        envelope: &SignedPolicyEnvelope,
        now_ms: i64,
    ) -> Result<DeploymentPolicy, PolicyFailureKind> {
        if envelope.schema_version != DEPLOYMENT_POLICY_SCHEMA_VERSION
            || envelope.policy.schema_version != DEPLOYMENT_POLICY_SCHEMA_VERSION
        {
            return Err(PolicyFailureKind::UnknownSchema);
        }
        let policy = &envelope.policy;
        if policy.managed {
            let Some(sig_raw) = envelope
                .signature
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            else {
                return Err(PolicyFailureKind::InvalidSignature);
            };
            let key = self
                .keys
                .iter()
                .find(|key| !key.key_id.is_empty() && key.key_id == envelope.key_id)
                .or_else(|| {
                    (envelope.key_id.is_empty() && self.keys.len() == 1)
                        .then(|| self.keys.first())
                        .flatten()
                })
                .ok_or(PolicyFailureKind::InvalidSignature)?;
            if (key.not_before_ms > 0 && now_ms < key.not_before_ms)
                || (key.not_after_ms > 0 && now_ms > key.not_after_ms)
            {
                return Err(PolicyFailureKind::InvalidSignature);
            }
            let key_bytes = decode_key_or_signature(&key.public_key)
                .ok_or(PolicyFailureKind::InvalidSignature)?;
            let key_array: [u8; 32] = key_bytes
                .try_into()
                .map_err(|_| PolicyFailureKind::InvalidSignature)?;
            let verifying_key = VerifyingKey::from_bytes(&key_array)
                .map_err(|_| PolicyFailureKind::InvalidSignature)?;
            let sig_bytes =
                decode_key_or_signature(sig_raw).ok_or(PolicyFailureKind::InvalidSignature)?;
            let sig_array: [u8; 64] = sig_bytes
                .try_into()
                .map_err(|_| PolicyFailureKind::InvalidSignature)?;
            let signature = Signature::from_bytes(&sig_array);
            let message = policy_signing_bytes(policy)?;
            verifying_key
                .verify_strict(&message, &signature)
                .map_err(|_| PolicyFailureKind::InvalidSignature)?;
            if policy.mode == DeploymentMode::Standalone {
                return Err(PolicyFailureKind::CapabilityMismatch);
            }
        } else if policy.mode == DeploymentMode::ManagedGateway {
            return Err(PolicyFailureKind::CapabilityMismatch);
        }
        Ok(policy.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyEnforcementState {
    Active,
    OfflineGrace,
    Locked(PolicyFailureKind),
}

pub fn evaluate_policy_state(policy: &DeploymentPolicy, now_ms: i64) -> PolicyEnforcementState {
    if policy.expires_at_ms > 0 && now_ms > policy.expires_at_ms {
        if policy.offline_grace_exceeded_at(now_ms) {
            PolicyEnforcementState::Locked(PolicyFailureKind::OfflineGraceExceeded)
        } else {
            PolicyEnforcementState::OfflineGrace
        }
    } else {
        PolicyEnforcementState::Active
    }
}

pub fn map_control_plane_error(err: &ControlPlaneError) -> PolicyFailureKind {
    match err {
        ControlPlaneError::NotSupported
        | ControlPlaneError::Protocol(_)
        | ControlPlaneError::InvalidResponse(_) => PolicyFailureKind::CapabilityMismatch,
        ControlPlaneError::Unauthorized | ControlPlaneError::Forbidden => {
            PolicyFailureKind::InvalidSignature
        }
        ControlPlaneError::GatewayUnavailable(_) => PolicyFailureKind::GatewayUnavailable,
    }
}

pub fn fail_closed_for_failure(kind: PolicyFailureKind) -> FailClosedAction {
    cnx_protocol::fail_closed_action(kind)
}

pub fn default_managed_policy_path(app_name: &str) -> PathBuf {
    let brand = app_name.trim();
    let brand = if brand.is_empty() {
        "codex-native"
    } else {
        brand
    };
    if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support")
            .join(brand)
            .join("managed-policy.json")
    } else if cfg!(windows) {
        std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
            .join(brand)
            .join("managed-policy.json")
    } else {
        PathBuf::from("/etc")
            .join(brand.to_ascii_lowercase())
            .join("managed-policy.json")
    }
}

pub fn load_verified_policy_file(
    path: &Path,
    trust: &PolicyTrustStore,
    now_ms: i64,
) -> Result<DeploymentPolicy, PolicyFailureKind> {
    if !path.exists() {
        return Err(PolicyFailureKind::MissingPolicy);
    }
    let raw = std::fs::read_to_string(path).map_err(|_| PolicyFailureKind::MissingPolicy)?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|_| PolicyFailureKind::MissingPolicy)?;
    let envelope = if value.get("policy").is_some() {
        serde_json::from_value::<SignedPolicyEnvelope>(value)
            .map_err(|_| PolicyFailureKind::MissingPolicy)?
    } else {
        let policy = serde_json::from_value::<DeploymentPolicy>(value)
            .map_err(|_| PolicyFailureKind::MissingPolicy)?;
        SignedPolicyEnvelope {
            policy,
            ..SignedPolicyEnvelope::default()
        }
    };
    trust.verify_envelope(&envelope, now_ms)
}

pub struct PolicyFileAdapter {
    path: PathBuf,
    trust: PolicyTrustStore,
}

impl PolicyFileAdapter {
    pub fn new(path: impl Into<PathBuf>, trust: PolicyTrustStore) -> Self {
        Self {
            path: path.into(),
            trust,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load_verified(&self, now_ms: i64) -> Result<DeploymentPolicy, PolicyFailureKind> {
        load_verified_policy_file(&self.path, &self.trust, now_ms)
    }

    pub fn shared(self) -> Arc<dyn ControlPlaneAdapter> {
        Arc::new(self)
    }
}

impl ControlPlaneAdapter for PolicyFileAdapter {
    fn kind(&self) -> &'static str {
        "file"
    }

    fn report_audit(
        &self,
        _envelope: cnx_protocol::AuditEnvelope,
    ) -> futures::future::BoxFuture<'_, ControlPlaneResult<()>> {
        use futures::FutureExt as _;
        async { Err(ControlPlaneError::NotSupported) }.boxed()
    }

    fn fetch_policy(&self) -> BoxFuture<'_, ControlPlaneResult<SignedPolicyEnvelope>> {
        async move {
            if !self.path.exists() {
                return Err(ControlPlaneError::Protocol(format!(
                    "managed policy file not found: {}",
                    self.path.display()
                )));
            }
            let raw = std::fs::read_to_string(&self.path)
                .map_err(|err| ControlPlaneError::GatewayUnavailable(err.to_string()))?;
            let value: serde_json::Value = serde_json::from_str(&raw)
                .map_err(|err| ControlPlaneError::InvalidResponse(err.to_string()))?;
            if value.get("policy").is_some() {
                serde_json::from_value::<SignedPolicyEnvelope>(value)
                    .map_err(|err| ControlPlaneError::InvalidResponse(err.to_string()))
            } else {
                let policy = serde_json::from_value::<DeploymentPolicy>(value)
                    .map_err(|err| ControlPlaneError::InvalidResponse(err.to_string()))?;
                Ok(SignedPolicyEnvelope {
                    policy,
                    ..SignedPolicyEnvelope::default()
                })
            }
        }
        .boxed()
    }
}

pub fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(&digest)
}

pub fn verify_signed_policy(
    envelope: &SignedPolicyEnvelope,
    trust: &PolicyTrustStore,
    now_ms: i64,
) -> Result<DeploymentPolicy, PolicyFailureKind> {
    trust.verify_envelope(envelope, now_ms)
}

pub const AUDIT_GENESIS_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
pub const DEFAULT_AUDIT_OUTBOX_CAPACITY: usize = 2048;
const MAX_AUDIT_SUMMARY_CHARS: usize = 512;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AuditDraft {
    pub event_type: String,
    pub session_id: String,
    pub trace_id: String,
    pub tool_name: String,
    pub decision: String,
    pub args_summary: String,
    pub result_summary: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AuditOutboxContext {
    #[serde(default)]
    pub policy_version: String,
    #[serde(default)]
    pub tenant_id: String,
    #[serde(default)]
    pub device_id: String,
}

impl Default for AuditOutboxContext {
    fn default() -> Self {
        Self {
            policy_version: "standalone".into(),
            tenant_id: String::new(),
            device_id: String::new(),
        }
    }
}

#[derive(Clone)]
pub struct AuditSigner {
    pub key_id: String,
    signing_key: ed25519_dalek::SigningKey,
}

impl AuditSigner {
    pub fn new(key_id: impl Into<String>, secret_key: [u8; 32]) -> Self {
        Self {
            key_id: key_id.into(),
            signing_key: ed25519_dalek::SigningKey::from_bytes(&secret_key),
        }
    }

    pub fn public_key_hex(&self) -> String {
        hex_encode(self.signing_key.verifying_key().as_bytes())
    }

    /// Loads a 32-byte Ed25519 seed from `CODEX_NATIVE_AUDIT_SIGNING_KEY`
    /// (hex or base64). `CODEX_NATIVE_AUDIT_KEY_ID` optionally sets the key id.
    pub fn from_env() -> Option<Self> {
        let raw = std::env::var("CODEX_NATIVE_AUDIT_SIGNING_KEY").ok()?;
        let bytes = decode_key_or_signature(raw.trim())?;
        let secret: [u8; 32] = bytes.try_into().ok()?;
        let key_id = std::env::var("CODEX_NATIVE_AUDIT_KEY_ID")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "device".into());
        Some(Self::new(key_id, secret))
    }

    pub fn sign_bytes(&self, message: &[u8]) -> Vec<u8> {
        use ed25519_dalek::Signer as _;
        self.signing_key.sign(message).to_bytes().to_vec()
    }

    pub fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        let Ok(sig_array) = <[u8; 64]>::try_from(signature) else {
            return false;
        };
        let signature = Signature::from_bytes(&sig_array);
        self.signing_key
            .verifying_key()
            .verify_strict(message, &signature)
            .is_ok()
    }
}

#[derive(serde::Serialize)]
struct AuditHashPayload<'a> {
    id: &'a str,
    timestamp_ms: i64,
    event_type: &'a str,
    policy_version: &'a str,
    tenant_id: &'a str,
    device_id: &'a str,
    session_id: &'a str,
    trace_id: &'a str,
    tool_name: &'a str,
    decision: &'a str,
    args_summary: &'a str,
    result_summary: &'a str,
    prev_hash: &'a str,
    sequence: u64,
}

pub fn audit_entry_hash(entry: &cnx_protocol::AuditEnvelope) -> String {
    let payload = AuditHashPayload {
        id: &entry.id,
        timestamp_ms: entry.timestamp_ms,
        event_type: &entry.event_type,
        policy_version: &entry.policy_version,
        tenant_id: &entry.tenant_id,
        device_id: &entry.device_id,
        session_id: &entry.session_id,
        trace_id: &entry.trace_id,
        tool_name: &entry.tool_name,
        decision: &entry.decision,
        args_summary: &entry.args_summary,
        result_summary: &entry.result_summary,
        prev_hash: &entry.prev_hash,
        sequence: entry.sequence,
    };
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    format!("sha256:{}", sha256_hex_bytes(&bytes))
}

fn audit_signature_bytes(entry_hash: &str) -> Vec<u8> {
    let mut out = b"agent-audit/v1\0".to_vec();
    out.extend_from_slice(entry_hash.as_bytes());
    out
}

fn clamp_summary(raw: &str) -> String {
    let clipped: String = raw
        .replace(['\n', '\r'], " ")
        .chars()
        .take(MAX_AUDIT_SUMMARY_CHARS)
        .collect();
    clipped
}

pub struct AuditOutbox {
    path: PathBuf,
    max_entries: usize,
    context: AuditOutboxContext,
}

impl AuditOutbox {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            max_entries: DEFAULT_AUDIT_OUTBOX_CAPACITY,
            context: AuditOutboxContext::default(),
        }
    }

    pub fn with_max_entries(mut self, max_entries: usize) -> Self {
        self.max_entries = max_entries.max(1);
        self
    }

    pub fn with_context(mut self, context: AuditOutboxContext) -> Self {
        self.context = context;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn read_entries(&self) -> Vec<cnx_protocol::AuditEnvelope> {
        let Ok(raw) = std::fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        raw.lines()
            .filter_map(|line| {
                let clean = line.trim();
                if clean.is_empty() {
                    None
                } else {
                    serde_json::from_str::<cnx_protocol::AuditEnvelope>(clean).ok()
                }
            })
            .collect()
    }

    pub fn pending_count(&self) -> usize {
        self.read_entries().len()
    }

    pub fn is_full(&self) -> bool {
        self.pending_count() >= self.max_entries
    }

    pub fn append(
        &self,
        draft: AuditDraft,
        dlp: &crate::dlp::DlpConfig,
        signer: Option<&AuditSigner>,
        now_ms: i64,
    ) -> Result<cnx_protocol::AuditEnvelope, PolicyFailureKind> {
        let entries = self.read_entries();
        if entries.len() >= self.max_entries {
            return Err(PolicyFailureKind::AuditOutboxFull);
        }
        let (args_summary, _) = crate::dlp::redact_outbound_text(&draft.args_summary, dlp);
        let (result_summary, _) = crate::dlp::redact_outbound_text(&draft.result_summary, dlp);
        let seq = entries.len();
        let mut envelope = cnx_protocol::AuditEnvelope {
            id: format!("evt-{now_ms}-{seq}"),
            sequence: seq as u64 + 1,
            timestamp_ms: now_ms,
            event_type: draft.event_type,
            policy_version: self.context.policy_version.clone(),
            tenant_id: self.context.tenant_id.clone(),
            device_id: self.context.device_id.clone(),
            session_id: draft.session_id,
            trace_id: draft.trace_id,
            tool_name: draft.tool_name,
            decision: draft.decision,
            args_summary: clamp_summary(&args_summary),
            result_summary: clamp_summary(&result_summary),
            prev_hash: entries
                .last()
                .map(|entry| entry.entry_hash.clone())
                .unwrap_or_else(|| AUDIT_GENESIS_HASH.to_string()),
            entry_hash: String::new(),
            signature: None,
        };
        envelope.entry_hash = audit_entry_hash(&envelope);
        if let Some(signer) = signer {
            use ed25519_dalek::Signer as _;
            let sig = signer
                .signing_key
                .sign(&audit_signature_bytes(&envelope.entry_hash));
            envelope.signature = Some(format!("ed25519:{}", hex_encode(&sig.to_bytes())));
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| PolicyFailureKind::MissingPolicy)?;
        }
        let mut line =
            serde_json::to_string(&envelope).map_err(|_| PolicyFailureKind::CapabilityMismatch)?;
        line.push('\n');
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|_| PolicyFailureKind::MissingPolicy)?;
        file.write_all(line.as_bytes())
            .map_err(|_| PolicyFailureKind::MissingPolicy)?;
        Ok(envelope)
    }

    pub fn flush_to<'a>(
        &'a self,
        adapter: &'a dyn ControlPlaneAdapter,
    ) -> BoxFuture<'a, ControlPlaneResult<usize>> {
        async move {
            let entries = self.read_entries();
            if entries.is_empty() {
                return Ok(0);
            }
            let mut uploaded = 0usize;
            for (index, entry) in entries.iter().enumerate() {
                match adapter.report_audit(entry.clone()).await {
                    Ok(()) => uploaded += 1,
                    Err(err) => {
                        let remaining = &entries[index..];
                        let mut body = String::new();
                        for item in remaining {
                            if let Ok(line) = serde_json::to_string(item) {
                                body.push_str(&line);
                                body.push('\n');
                            }
                        }
                        let _ = std::fs::write(&self.path, body);
                        return Err(err);
                    }
                }
            }
            let _ = std::fs::remove_file(&self.path);
            Ok(uploaded)
        }
        .boxed()
    }
}

pub fn verify_audit_chain(entries: &[cnx_protocol::AuditEnvelope]) -> bool {
    let mut prev = AUDIT_GENESIS_HASH.to_string();
    for entry in entries {
        if entry.prev_hash != prev {
            return false;
        }
        if audit_entry_hash(entry) != entry.entry_hash {
            return false;
        }
        prev = entry.entry_hash.clone();
    }
    true
}

// The runtime policy store lives in the policy crate so every layer (runtime,
// tools, sandbox, desktop) reads the same fail-closed state without depending
// on the UI/app layer. `cnx-app` re-exports it as `DeploymentPolicyStore`.

pub fn policy_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn now_unix_ms() -> i64 {
    policy_now_ms()
}

#[derive(Clone)]
struct DeploymentStoreState {
    policy: Arc<DeploymentPolicy>,
    fatal_error: Option<PolicyFailureKind>,
    gateway_unreachable: bool,
    last_sync_ms: i64,
    source: String,
}

pub struct DeploymentPolicyStore {
    state: RwLock<DeploymentStoreState>,
    trust: PolicyTrustStore,
    adapter: RwLock<Arc<dyn ControlPlaneAdapter>>,
    audit_path: PathBuf,
    audit_capacity: usize,
    gateway_token: RwLock<Option<String>>,
}

impl DeploymentPolicyStore {
    pub fn standalone() -> Arc<Self> {
        Self::standalone_with_audit(default_audit_outbox_path(), DEFAULT_AUDIT_OUTBOX_CAPACITY)
    }

    pub fn standalone_with_audit(audit_path: impl Into<PathBuf>, capacity: usize) -> Arc<Self> {
        let store = Arc::new(Self {
            state: RwLock::new(DeploymentStoreState {
                policy: Arc::new(DeploymentPolicy::standalone()),
                fatal_error: None,
                gateway_unreachable: false,
                last_sync_ms: now_unix_ms(),
                source: "standalone".into(),
            }),
            trust: PolicyTrustStore::default(),
            adapter: RwLock::new(Arc::new(cnx_providers::StandaloneAdapter)),
            audit_path: audit_path.into(),
            audit_capacity: capacity.max(1),
            gateway_token: RwLock::new(None),
        });
        store.sync_provider_gate();
        store
    }

    pub fn managed_from_file(
        path: impl Into<PathBuf>,
        trust: PolicyTrustStore,
        now_ms: i64,
    ) -> Arc<Self> {
        Self::managed_from_file_with_audit(
            path,
            trust,
            now_ms,
            default_audit_outbox_path(),
            DEFAULT_AUDIT_OUTBOX_CAPACITY,
        )
    }

    pub fn managed_from_file_with_audit(
        path: impl Into<PathBuf>,
        trust: PolicyTrustStore,
        now_ms: i64,
        audit_path: impl Into<PathBuf>,
        capacity: usize,
    ) -> Arc<Self> {
        let path = path.into();
        let adapter = Arc::new(PolicyFileAdapter::new(path.clone(), trust.clone()));
        let adapter_trait: Arc<dyn ControlPlaneAdapter> = adapter.clone();
        let store = Self {
            state: RwLock::new(DeploymentStoreState {
                policy: Arc::new(DeploymentPolicy::managed_preset(
                    cnx_protocol::NetworkMode::Intranet,
                    String::new(),
                    "unavailable",
                )),
                fatal_error: None,
                gateway_unreachable: false,
                last_sync_ms: now_ms,
                source: format!("file:{}", path.display()),
            }),
            trust,
            adapter: RwLock::new(adapter_trait),
            audit_path: audit_path.into(),
            audit_capacity: capacity.max(1),
            gateway_token: RwLock::new(None),
        };
        match adapter.load_verified(now_ms) {
            Ok(policy) => {
                let mut guard = store.state.write().unwrap();
                guard.policy = Arc::new(policy);
                guard.fatal_error = None;
            }
            Err(kind) => {
                let mut guard = store.state.write().unwrap();
                guard.fatal_error = Some(kind);
            }
        }
        let store = Arc::new(store);
        store.sync_provider_gate();
        store
    }

    pub fn managed_from_gateway(
        gateway_url: impl Into<String>,
        trust: PolicyTrustStore,
        now_ms: i64,
    ) -> Arc<Self> {
        let gateway_url = gateway_url.into();
        let adapter: Arc<dyn ControlPlaneAdapter> =
            Arc::new(cnx_providers::ElygateAdapter::new(gateway_url.clone()));
        let store = Self {
            state: RwLock::new(DeploymentStoreState {
                policy: Arc::new(DeploymentPolicy::managed_preset(
                    cnx_protocol::NetworkMode::Intranet,
                    gateway_url.clone(),
                    "prebound",
                )),
                fatal_error: Some(PolicyFailureKind::MissingPolicy),
                gateway_unreachable: false,
                last_sync_ms: now_ms,
                source: format!("gateway:{gateway_url}"),
            }),
            trust,
            adapter: RwLock::new(adapter),
            audit_path: default_audit_outbox_path(),
            audit_capacity: DEFAULT_AUDIT_OUTBOX_CAPACITY,
            gateway_token: RwLock::new(None),
        };
        if let Ok(cached) = store.load_policy_cache(now_ms) {
            let mut guard = store.state.write().unwrap();
            guard.policy = Arc::new(cached.envelope.policy);
            guard.fatal_error = None;
            guard.source = format!("cache:{gateway_url}");
        }
        let store = Arc::new(store);
        store.sync_provider_gate();
        store
    }

    /// Uses `CODEX_NATIVE_MANAGED_POLICY` if set, otherwise the platform default
    /// managed policy path when that file exists, or an OEM pre-bound enterprise
    /// control-plane URL (`APP_CONTROL_PLANE_URL`). No file/gateway means standalone.
    pub fn from_host_environment(app_name: &str) -> Arc<Self> {
        let explicit = std::env::var_os("CODEX_NATIVE_MANAGED_POLICY").map(PathBuf::from);
        match explicit {
            Some(path) => {
                // An explicitly configured managed policy that is missing must
                // fail closed, never silently fall back to Standalone.
                Self::managed_from_file(path, PolicyTrustStore::from_env(), now_unix_ms())
            }
            None => {
                let path = default_managed_policy_path(app_name);
                if path.exists() {
                    Self::managed_from_file(path, PolicyTrustStore::from_env(), now_unix_ms())
                } else if let Some(gateway_url) =
                    cnx_protocol::AppIdentity::default_control_plane_url()
                {
                    Self::managed_from_gateway(
                        gateway_url,
                        PolicyTrustStore::from_env(),
                        now_unix_ms(),
                    )
                } else {
                    Self::standalone()
                }
            }
        }
    }

    pub fn policy(&self) -> Arc<DeploymentPolicy> {
        self.state.read().unwrap().policy.clone()
    }

    pub fn fatal_error(&self) -> Option<PolicyFailureKind> {
        self.state.read().unwrap().fatal_error
    }

    pub fn last_sync_ms(&self) -> i64 {
        self.state.read().unwrap().last_sync_ms
    }

    pub fn source(&self) -> String {
        self.state.read().unwrap().source.clone()
    }

    pub fn gateway_unreachable(&self) -> bool {
        self.state.read().unwrap().gateway_unreachable
    }

    pub fn is_managed(&self) -> bool {
        self.policy().mode != DeploymentMode::Standalone
    }

    pub fn effective_state(&self, now_ms: i64) -> PolicyEnforcementState {
        let guard = self.state.read().unwrap();
        if let Some(kind) = guard.fatal_error {
            return PolicyEnforcementState::Locked(kind);
        }
        evaluate_policy_state(&guard.policy, now_ms)
    }

    pub fn is_locked(&self, now_ms: i64) -> bool {
        matches!(
            self.effective_state(now_ms),
            PolicyEnforcementState::Locked(_)
        )
    }

    pub fn allow_high_risk_action(&self, now_ms: i64) -> bool {
        match self.effective_state(now_ms) {
            PolicyEnforcementState::Locked(_) => false,
            PolicyEnforcementState::OfflineGrace => {
                self.policy().high_risk_offline_allowed_at(now_ms)
            }
            PolicyEnforcementState::Active => true,
        }
    }

    pub fn allow_model(&self, model: &str, now_ms: i64) -> bool {
        if self.is_locked(now_ms) {
            return false;
        }
        self.policy().model_allowed(model)
    }

    pub fn gateway_base_url(&self) -> Option<String> {
        let policy = self.policy();
        if policy.mode == DeploymentMode::ManagedGateway
            && !policy.gateway.base_url.trim().is_empty()
        {
            Some(policy.gateway.base_url.clone())
        } else {
            None
        }
    }

    pub fn mcp_url(&self) -> Option<String> {
        let policy = self.policy();
        if policy.mode == DeploymentMode::ManagedGateway
            && !policy.gateway.mcp_url.trim().is_empty()
        {
            Some(policy.gateway.mcp_url.clone())
        } else {
            None
        }
    }

    pub fn set_gateway_token(&self, token: Option<String>) {
        let cleaned = token
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        *self.gateway_token.write().unwrap() = cleaned;
        self.sync_provider_gate();
    }

    pub fn sync_provider_gate(&self) {
        let policy = self.policy();
        let (locked, locked_reason, offline_grace) = match self.effective_state(now_unix_ms()) {
            PolicyEnforcementState::Active => (false, None, false),
            PolicyEnforcementState::OfflineGrace => (false, None, true),
            PolicyEnforcementState::Locked(kind) => (true, Some(kind), false),
        };
        let gateway_token = self.gateway_token.read().unwrap().clone();
        cnx_providers::control_plane::set_active_gateway_policy(
            cnx_providers::control_plane::ActiveGatewayGate {
                policy: (*policy).clone(),
                locked,
                locked_reason,
                offline_grace,
                gateway_token,
            },
        );
    }

    pub fn gateway_token(&self) -> Option<String> {
        self.gateway_token.read().unwrap().clone()
    }

    pub fn audit_context(&self) -> AuditOutboxContext {
        let policy = self.policy();
        AuditOutboxContext {
            policy_version: policy.policy_version.clone(),
            tenant_id: policy.tenant_id.clone(),
            device_id: policy.device_id.clone(),
        }
    }

    pub fn record_audit(
        &self,
        draft: AuditDraft,
        dlp: &crate::dlp::DlpConfig,
        signer: Option<&AuditSigner>,
        now_ms: i64,
    ) -> Result<cnx_protocol::AuditEnvelope, PolicyFailureKind> {
        self.current_audit_outbox()
            .append(draft, dlp, signer, now_ms)
    }

    pub fn current_audit_outbox(&self) -> AuditOutbox {
        AuditOutbox::new(self.audit_path.clone())
            .with_max_entries(self.audit_capacity)
            .with_context(self.audit_context())
    }

    pub fn verify_and_apply(
        &self,
        envelope: &SignedPolicyEnvelope,
        now_ms: i64,
        source: impl Into<String>,
    ) -> Result<DeploymentPolicy, PolicyFailureKind> {
        match verify_signed_policy(envelope, &self.trust, now_ms) {
            Ok(policy) => {
                let mut guard = self.state.write().unwrap();
                let previous_issued = guard.policy.issued_at_ms;
                if policy.managed
                    && previous_issued > 0
                    && policy.issued_at_ms > 0
                    && policy.issued_at_ms < previous_issued
                {
                    guard.fatal_error = Some(PolicyFailureKind::PolicyRollback);
                    guard.last_sync_ms = now_ms;
                    drop(guard);
                    self.sync_provider_gate();
                    return Err(PolicyFailureKind::PolicyRollback);
                }
                guard.policy = Arc::new(policy.clone());
                guard.fatal_error = None;
                guard.gateway_unreachable = false;
                guard.last_sync_ms = now_ms;
                guard.source = source.into();
                drop(guard);
                let _ = self.save_policy_cache(envelope, now_ms);
                self.sync_provider_gate();
                Ok(policy)
            }
            Err(kind) => {
                {
                    let mut guard = self.state.write().unwrap();
                    guard.fatal_error = Some(kind);
                    guard.last_sync_ms = now_ms;
                }
                self.sync_provider_gate();
                Err(kind)
            }
        }
    }

    pub fn reload_from_adapter<'a>(
        &'a self,
        adapter: &'a dyn ControlPlaneAdapter,
        now_ms: i64,
    ) -> futures::future::BoxFuture<'a, Result<DeploymentPolicy, PolicyFailureKind>> {
        use futures::FutureExt as _;
        async move {
            match adapter.fetch_policy().await {
                Ok(envelope) => {
                    self.verify_and_apply(&envelope, now_ms, format!("adapter:{}", adapter.kind()))
                }
                Err(err) => {
                    let kind = map_control_plane_error(&err);
                    let mut guard = self.state.write().unwrap();
                    guard.last_sync_ms = now_ms;
                    let cached_ok = guard.policy.mode == DeploymentMode::ManagedGateway
                        && guard.fatal_error.is_none()
                        && guard.policy.expires_at_ms > 0;
                    if kind == PolicyFailureKind::GatewayUnavailable && cached_ok {
                        guard.gateway_unreachable = true;
                        drop(guard);
                        self.sync_provider_gate();
                        return Err(kind);
                    }
                    guard.fatal_error = Some(kind);
                    drop(guard);
                    self.sync_provider_gate();
                    Err(kind)
                }
            }
        }
        .boxed()
    }

    pub fn cache_store(&self) -> PolicyCacheStore {
        PolicyCacheStore::new(default_policy_cache_path())
    }

    pub fn save_policy_cache(
        &self,
        envelope: &SignedPolicyEnvelope,
        now_ms: i64,
    ) -> Result<(), PolicyFailureKind> {
        self.cache_store().save(envelope, now_ms)
    }

    pub fn load_policy_cache(&self, now_ms: i64) -> Result<CachedPolicyRecord, PolicyFailureKind> {
        self.cache_store().load(&self.trust, now_ms)
    }

    pub fn flush_audit(&self) -> futures::future::BoxFuture<'_, Result<usize, PolicyFailureKind>> {
        use futures::FutureExt as _;
        async move {
            let policy = self.policy();
            if !policy.managed {
                return Ok(0);
            }
            if policy.gateway.base_url.trim().is_empty() {
                return Err(PolicyFailureKind::GatewayUnavailable);
            }
            let mut adapter = cnx_providers::ElygateAdapter::from_policy(&policy);
            if let Some(token) = self.gateway_token() {
                adapter = adapter.with_bearer_token(token);
            }
            let outbox = self.current_audit_outbox();
            outbox
                .flush_to(&adapter)
                .await
                .map_err(|err| map_control_plane_error(&err))
        }
        .boxed()
    }

    pub fn replace_adapter(&self, adapter: Arc<dyn ControlPlaneAdapter>) {
        *self.adapter.write().unwrap() = adapter;
    }

    pub fn adapter_kind(&self) -> &'static str {
        self.adapter.read().unwrap().kind()
    }

    pub fn reload(
        &self,
        now_ms: i64,
    ) -> futures::future::BoxFuture<'_, Result<DeploymentPolicy, PolicyFailureKind>> {
        use futures::FutureExt as _;
        let adapter = self.adapter.read().unwrap().clone();
        async move { self.reload_from_adapter(adapter.as_ref(), now_ms).await }.boxed()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CachedPolicyRecord {
    pub envelope: SignedPolicyEnvelope,
    pub cached_at_ms: i64,
    pub last_verified_ms: i64,
}

pub struct PolicyCacheStore {
    path: PathBuf,
}

impl PolicyCacheStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn save(
        &self,
        envelope: &SignedPolicyEnvelope,
        cached_at_ms: i64,
    ) -> Result<(), PolicyFailureKind> {
        let existing = self.read_raw().ok();
        if let Some(existing) = existing {
            if existing.envelope.policy.issued_at_ms > 0
                && envelope.policy.issued_at_ms > 0
                && envelope.policy.issued_at_ms < existing.envelope.policy.issued_at_ms
            {
                return Err(PolicyFailureKind::PolicyRollback);
            }
        }
        let record = CachedPolicyRecord {
            envelope: envelope.clone(),
            cached_at_ms,
            last_verified_ms: cached_at_ms,
        };
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| PolicyFailureKind::MissingPolicy)?;
        }
        let body = serde_json::to_vec_pretty(&record)
            .map_err(|_| PolicyFailureKind::CapabilityMismatch)?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, body).map_err(|_| PolicyFailureKind::MissingPolicy)?;
        std::fs::rename(&tmp, &self.path).map_err(|_| PolicyFailureKind::MissingPolicy)?;
        Ok(())
    }

    fn read_raw(&self) -> Result<CachedPolicyRecord, PolicyFailureKind> {
        if !self.path.exists() {
            return Err(PolicyFailureKind::MissingPolicy);
        }
        let raw =
            std::fs::read_to_string(&self.path).map_err(|_| PolicyFailureKind::MissingPolicy)?;
        serde_json::from_str(&raw).map_err(|_| PolicyFailureKind::MissingPolicy)
    }

    pub fn load(
        &self,
        trust: &PolicyTrustStore,
        now_ms: i64,
    ) -> Result<CachedPolicyRecord, PolicyFailureKind> {
        let mut record = self.read_raw()?;
        let policy = verify_signed_policy(&record.envelope, trust, now_ms)?;
        match evaluate_policy_state(&policy, now_ms) {
            PolicyEnforcementState::Locked(kind) => return Err(kind),
            PolicyEnforcementState::Active | PolicyEnforcementState::OfflineGrace => {}
        }
        record.last_verified_ms = now_ms;
        Ok(record)
    }
}

pub fn default_policy_cache_path() -> PathBuf {
    let slug = cnx_protocol::AppIdentity::compiled_slug();
    let dot_dir = format!(".{slug}");
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    match home {
        Some(dir) => dir.join(dot_dir).join("deployment-policy-cache.json"),
        None => std::env::temp_dir().join(format!("{slug}-deployment-policy-cache.json")),
    }
}

pub fn default_audit_outbox_path() -> PathBuf {
    let slug = cnx_protocol::AppIdentity::compiled_slug();
    let dot_dir = format!(".{slug}");
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    match home {
        Some(dir) => dir.join(dot_dir).join("audit_outbox.jsonl"),
        None => std::env::temp_dir().join(format!("{slug}-audit-outbox.jsonl")),
    }
}

static GLOBAL_DEPLOYMENT_STORE: OnceLock<RwLock<Option<Arc<DeploymentPolicyStore>>>> =
    OnceLock::new();
static FALLBACK_DEPLOYMENT_STORE: OnceLock<Arc<DeploymentPolicyStore>> = OnceLock::new();

pub fn install_global_deployment_store(store: Arc<DeploymentPolicyStore>) {
    let slot = GLOBAL_DEPLOYMENT_STORE.get_or_init(|| RwLock::new(None));
    *slot.write().unwrap() = Some(store);
}

pub fn global_deployment_store() -> Arc<DeploymentPolicyStore> {
    if let Some(slot) = GLOBAL_DEPLOYMENT_STORE.get() {
        if let Some(store) = slot.read().unwrap().clone() {
            return store;
        }
    }
    FALLBACK_DEPLOYMENT_STORE
        .get_or_init(DeploymentPolicyStore::standalone)
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dlp::DlpConfig;
    use cnx_protocol::NetworkMode;
    use ed25519_dalek::Signer as _;

    fn signed_policy(
        key_id: &str,
        signing_key: &ed25519_dalek::SigningKey,
        policy: DeploymentPolicy,
    ) -> SignedPolicyEnvelope {
        let message = policy_signing_bytes(&policy).unwrap();
        let signature = signing_key.sign(&message);
        SignedPolicyEnvelope {
            schema_version: DEPLOYMENT_POLICY_SCHEMA_VERSION,
            key_id: key_id.into(),
            issued_at_ms: 1,
            signature: Some(base64::engine::general_purpose::STANDARD.encode(signature.to_bytes())),
            policy,
        }
    }

    #[test]
    fn signed_policy_verifies_and_tampering_is_locked() {
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let public = hex_encode(signing_key.verifying_key().as_bytes());
        let trust = PolicyTrustStore::new(vec![TrustedPolicyKey::new("k1", public)]);
        let policy = DeploymentPolicy::managed_preset(
            NetworkMode::Intranet,
            "https://gateway.corp.example.com/v1",
            "v7",
        );
        let envelope = signed_policy("k1", &signing_key, policy.clone());
        let verified = verify_signed_policy(&envelope, &trust, 100).unwrap();
        assert_eq!(verified.policy_version, "v7");
        assert_eq!(
            evaluate_policy_state(&verified, 100),
            PolicyEnforcementState::Active
        );

        let mut tampered = envelope.clone();
        tampered
            .policy
            .network
            .allow_hosts
            .push("evil.example.com".into());
        assert_eq!(
            verify_signed_policy(&tampered, &trust, 100),
            Err(PolicyFailureKind::InvalidSignature)
        );

        let mut unsigned = envelope.clone();
        unsigned.signature = None;
        assert_eq!(
            verify_signed_policy(&unsigned, &trust, 100),
            Err(PolicyFailureKind::InvalidSignature)
        );

        let mut expired = verified.clone();
        expired.expires_at_ms = 1_000;
        expired.offline_grace_seconds = 60;
        assert_eq!(
            evaluate_policy_state(&expired, 999),
            PolicyEnforcementState::Active
        );
        assert_eq!(
            evaluate_policy_state(&expired, 1_001),
            PolicyEnforcementState::OfflineGrace
        );
        assert_eq!(
            evaluate_policy_state(&expired, 61_001),
            PolicyEnforcementState::Locked(PolicyFailureKind::OfflineGraceExceeded)
        );
    }

    #[test]
    fn audit_outbox_hashes_redacts_and_flushes() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = AuditOutbox::new(dir.path().join("outbox.jsonl"))
            .with_max_entries(4)
            .with_context(AuditOutboxContext {
                policy_version: "v7".into(),
                tenant_id: "t1".into(),
                device_id: "d1".into(),
            });
        let signer = AuditSigner::new("k1", [9u8; 32]);
        let dlp = DlpConfig::default();
        let e1 = outbox
            .append(
                AuditDraft {
                    event_type: "tool.call".into(),
                    session_id: "s1".into(),
                    trace_id: "trace-1".into(),
                    tool_name: "read_file".into(),
                    decision: "allowed".into(),
                    args_summary: "token=ghp_abcdefghijklmnopqrstuvwxyz0123456789".into(),
                    result_summary: "ok".into(),
                },
                &dlp,
                Some(&signer),
                100,
            )
            .unwrap();
        assert!(e1.args_summary.contains("<REDACTED:GITHUB_TOKEN>"));
        assert!(e1.signature.is_some());
        let e2 = outbox
            .append(
                AuditDraft {
                    event_type: "tool.result".into(),
                    session_id: "s1".into(),
                    trace_id: "trace-1".into(),
                    tool_name: "read_file".into(),
                    decision: "allowed".into(),
                    args_summary: "path=/tmp/a".into(),
                    result_summary: "done".into(),
                },
                &dlp,
                Some(&signer),
                101,
            )
            .unwrap();
        assert_eq!(e2.prev_hash, e1.entry_hash);
        let entries = outbox.read_entries();
        assert_eq!(entries.len(), 2);
        assert!(verify_audit_chain(&entries));
        let mut corrupted = entries.clone();
        corrupted[0].args_summary.push_str("tampered");
        assert!(!verify_audit_chain(&corrupted));

        let uploaded =
            futures::executor::block_on(outbox.flush_to(&cnx_providers::StandaloneAdapter))
                .unwrap();
        assert_eq!(uploaded, 2);
        assert_eq!(outbox.pending_count(), 0);
    }

    #[test]
    fn policy_cache_blocks_rollback_and_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PolicyCacheStore::new(dir.path().join("policy-cache.json"));
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[11u8; 32]);
        let public = hex_encode(signing_key.verifying_key().as_bytes());
        let trust = PolicyTrustStore::new(vec![TrustedPolicyKey::new("k1", public)]);
        let mut newer = DeploymentPolicy::managed_preset(
            NetworkMode::Intranet,
            "https://gateway.corp.example.com/v1",
            "v2",
        );
        newer.issued_at_ms = 2_000;
        newer.expires_at_ms = 20_000;
        newer.offline_grace_seconds = 10;
        let newer_env = signed_policy("k1", &signing_key, newer);
        cache.save(&newer_env, 2_000).unwrap();
        let loaded = cache.load(&trust, 3_000).unwrap();
        assert_eq!(loaded.envelope.policy.policy_version, "v2");

        let mut older = DeploymentPolicy::managed_preset(
            NetworkMode::Intranet,
            "https://gateway.corp.example.com/v1",
            "v1",
        );
        older.issued_at_ms = 1_000;
        older.expires_at_ms = 20_000;
        let older_env = signed_policy("k1", &signing_key, older);
        assert_eq!(
            cache.save(&older_env, 3_000),
            Err(PolicyFailureKind::PolicyRollback)
        );
        done_rollback_check(&cache, &trust);
        assert_eq!(
            cache
                .load(&trust, 25_000)
                .unwrap()
                .envelope
                .policy
                .policy_version,
            "v2"
        );
        assert_eq!(
            cache.load(&trust, 40_000),
            Err(PolicyFailureKind::OfflineGraceExceeded)
        );
    }

    fn done_rollback_check(cache: &PolicyCacheStore, trust: &PolicyTrustStore) {
        // After rejected rollback, the newer cached policy stays loadable.
        assert_eq!(
            cache
                .load(trust, 3_000)
                .unwrap()
                .envelope
                .policy
                .policy_version,
            "v2"
        );
    }

    #[test]
    fn managed_store_locks_on_tampered_policy_file_and_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let policy_path = dir.path().join("managed-policy.json");
        let audit_path = dir.path().join("outbox.jsonl");
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[13u8; 32]);
        let public = hex_encode(signing_key.verifying_key().as_bytes());
        let trust = PolicyTrustStore::new(vec![TrustedPolicyKey::new("k1", public.clone())]);
        let mut policy = DeploymentPolicy::managed_preset(
            NetworkMode::Intranet,
            "https://gateway.corp.example.com/v1",
            "v4",
        );
        policy.issued_at_ms = 500;
        policy.expires_at_ms = 50_000;
        policy.models.allowlist = vec!["qwen3-coder".into()];
        let envelope = signed_policy("k1", &signing_key, policy);
        std::fs::write(&policy_path, serde_json::to_vec_pretty(&envelope).unwrap()).unwrap();

        let store = DeploymentPolicyStore::managed_from_file_with_audit(
            &policy_path,
            trust.clone(),
            1_000,
            &audit_path,
            64,
        );
        assert_eq!(store.effective_state(1_000), PolicyEnforcementState::Active);
        assert!(store.allow_model("qwen3-coder", 1_000));
        assert!(!store.allow_model("gpt-5", 1_000));
        assert_eq!(
            store.gateway_base_url().as_deref(),
            Some("https://gateway.corp.example.com/v1")
        );

        let mut tampered = envelope.clone();
        tampered
            .policy
            .network
            .allow_hosts
            .push("evil.example.com".into());
        std::fs::write(&policy_path, serde_json::to_vec_pretty(&tampered).unwrap()).unwrap();
        let tampered_store = DeploymentPolicyStore::managed_from_file_with_audit(
            &policy_path,
            trust,
            1_000,
            &audit_path,
            64,
        );
        assert_eq!(
            tampered_store.fatal_error(),
            Some(PolicyFailureKind::InvalidSignature)
        );
        assert!(matches!(
            tampered_store.effective_state(1_000),
            PolicyEnforcementState::Locked(PolicyFailureKind::InvalidSignature)
        ));
        assert!(!tampered_store.allow_model("qwen3-coder", 1_000));
        assert!(!tampered_store.allow_high_risk_action(1_000));
        let _ = DeploymentPolicyStore::standalone();
    }

    struct UnavailablePolicyAdapter;

    impl ControlPlaneAdapter for UnavailablePolicyAdapter {
        fn kind(&self) -> &'static str {
            "unavailable-test"
        }

        fn fetch_policy(
            &self,
        ) -> futures::future::BoxFuture<'_, ControlPlaneResult<SignedPolicyEnvelope>> {
            use futures::FutureExt as _;
            async {
                Err(ControlPlaneError::GatewayUnavailable(
                    "simulated outage".into(),
                ))
            }
            .boxed()
        }
    }

    #[test]
    fn gateway_outage_keeps_valid_cached_policy_instead_of_deadlocking() {
        let dir = tempfile::tempdir().unwrap();
        let policy_path = dir.path().join("managed-policy.json");
        let audit_path = dir.path().join("outbox.jsonl");
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[17u8; 32]);
        let public = hex_encode(signing_key.verifying_key().as_bytes());
        let trust = PolicyTrustStore::new(vec![TrustedPolicyKey::new("k1", public)]);
        let mut policy = DeploymentPolicy::managed_preset(
            NetworkMode::Intranet,
            "https://gateway.corp.example.com/v1",
            "v5",
        );
        policy.issued_at_ms = 500;
        policy.expires_at_ms = 500_000;
        let envelope = signed_policy("k1", &signing_key, policy);
        std::fs::write(&policy_path, serde_json::to_vec_pretty(&envelope).unwrap()).unwrap();
        let store = DeploymentPolicyStore::managed_from_file_with_audit(
            &policy_path,
            trust,
            1_000,
            &audit_path,
            64,
        );
        let result = futures::executor::block_on(
            store.reload_from_adapter(&UnavailablePolicyAdapter, 2_000),
        );
        assert_eq!(result, Err(PolicyFailureKind::GatewayUnavailable));
        assert!(store.gateway_unreachable());
        assert_eq!(store.effective_state(2_000), PolicyEnforcementState::Active);
        let _ = DeploymentPolicyStore::standalone();
    }

    #[test]
    fn outbox_fails_closed_when_full() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = AuditOutbox::new(dir.path().join("outbox.jsonl")).with_max_entries(1);
        let draft = AuditDraft {
            event_type: "tool.call".into(),
            tool_name: "bash".into(),
            decision: "allowed".into(),
            ..AuditDraft::default()
        };
        outbox
            .append(draft.clone(), &DlpConfig::default(), None, 1)
            .unwrap();
        assert_eq!(
            outbox.append(draft, &DlpConfig::default(), None, 2),
            Err(PolicyFailureKind::AuditOutboxFull)
        );
    }
}
