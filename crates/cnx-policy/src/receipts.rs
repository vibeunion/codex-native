//! Signed, short-lived tool approval receipts for managed deployments.

use crate::deployment::{sha256_hex_bytes, AuditSigner};
use cnx_protocol::PolicyFailureKind;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const DEFAULT_MAX_APPROVAL_TTL_SECS: u64 = 900;
const MAX_RECEIPT_SUMMARY_CHARS: usize = 512;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalReceiptDraft {
    pub session_id: String,
    pub tool_name: String,
    pub args_summary: String,
    pub tool_schema_digest: Option<String>,
    pub decision: String,
    pub approved_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalReceipt {
    pub id: String,
    pub policy_version: String,
    pub tenant_id: String,
    pub device_id: String,
    pub session_id: String,
    pub tool_name: String,
    pub args_digest: String,
    pub args_summary: String,
    pub tool_schema_digest: Option<String>,
    pub decision: String,
    pub approved_by: String,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    pub signature: Option<String>,
}

impl ApprovalReceipt {
    pub fn is_expired(&self, now_ms: i64) -> bool {
        now_ms > self.expires_at_ms
    }

    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut out = b"agent-approval-receipt/v1\0".to_vec();
        for field in [
            self.id.as_str(),
            self.policy_version.as_str(),
            self.tenant_id.as_str(),
            self.device_id.as_str(),
            self.session_id.as_str(),
            self.tool_name.as_str(),
            self.args_digest.as_str(),
            self.args_summary.as_str(),
            self.tool_schema_digest.as_deref().unwrap_or(""),
            self.decision.as_str(),
            self.approved_by.as_str(),
        ] {
            out.extend_from_slice(field.as_bytes());
            out.push(0);
        }
        out.extend_from_slice(self.issued_at_ms.to_string().as_bytes());
        out.push(0);
        out.extend_from_slice(self.expires_at_ms.to_string().as_bytes());
        out
    }
}

pub struct ApprovalReceiptStore {
    path: PathBuf,
}

impl ApprovalReceiptStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn issue(
        &self,
        draft: ApprovalReceiptDraft,
        context: (String, String, String),
        max_ttl_secs: u64,
        signer: Option<&AuditSigner>,
        now_ms: i64,
    ) -> Result<ApprovalReceipt, PolicyFailureKind> {
        let ttl = max_ttl_secs.clamp(1, DEFAULT_MAX_APPROVAL_TTL_SECS);
        let args_digest = sha256_hex_bytes(draft.args_summary.as_bytes());
        let sequence = self.read_all().len();
        let id = format!("apr-{now_ms}-{sequence}");
        let mut receipt = ApprovalReceipt {
            id,
            policy_version: context.0,
            tenant_id: context.1,
            device_id: context.2,
            session_id: draft.session_id,
            tool_name: draft.tool_name,
            args_digest,
            args_summary: draft
                .args_summary
                .chars()
                .take(MAX_RECEIPT_SUMMARY_CHARS)
                .collect(),
            tool_schema_digest: draft.tool_schema_digest,
            decision: draft.decision,
            approved_by: draft.approved_by,
            issued_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add((ttl as i64).saturating_mul(1000)),
            signature: None,
        };
        if let Some(signer) = signer {
            let sig = signer.sign_bytes(&receipt.signing_bytes());
            receipt.signature = Some(format!("ed25519:{}", hex_encode(&sig)));
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| PolicyFailureKind::MissingPolicy)?;
        }
        let line =
            serde_json::to_string(&receipt).map_err(|_| PolicyFailureKind::CapabilityMismatch)?;
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|_| PolicyFailureKind::MissingPolicy)?;
        writeln!(file, "{line}").map_err(|_| PolicyFailureKind::MissingPolicy)?;
        Ok(receipt)
    }

    pub fn read_all(&self) -> Vec<ApprovalReceipt> {
        let Ok(raw) = std::fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        raw.lines()
            .filter_map(|line| serde_json::from_str::<ApprovalReceipt>(line.trim()).ok())
            .collect()
    }

    pub fn verify(
        &self,
        receipt_id: &str,
        signer: Option<&AuditSigner>,
        now_ms: i64,
    ) -> Result<ApprovalReceipt, PolicyFailureKind> {
        let receipt = self
            .read_all()
            .into_iter()
            .find(|item| item.id == receipt_id)
            .ok_or(PolicyFailureKind::InvalidSignature)?;
        if receipt.is_expired(now_ms) {
            return Err(PolicyFailureKind::ExpiredPolicy);
        }
        match (&receipt.signature, signer) {
            (Some(signature), Some(signer)) => {
                let raw = signature.strip_prefix("ed25519:").unwrap_or(signature);
                let bytes = hex_decode(raw).ok_or(PolicyFailureKind::InvalidSignature)?;
                if !signer.verify(&receipt.signing_bytes(), &bytes) {
                    return Err(PolicyFailureKind::InvalidSignature);
                }
            }
            (Some(_), None) => return Err(PolicyFailureKind::InvalidSignature),
            (None, Some(_)) => return Err(PolicyFailureKind::InvalidSignature),
            (None, None) => {}
        }
        Ok(receipt)
    }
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

pub fn default_approval_receipt_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    match home {
        Some(dir) => dir.join(".codex-native").join("approval_receipts.jsonl"),
        None => std::env::temp_dir().join("codex-native-approval-receipts.jsonl"),
    }
}

static GLOBAL_RECEIPT_STORE: OnceLock<ApprovalReceiptStore> = OnceLock::new();

pub fn global_approval_receipt_store() -> &'static ApprovalReceiptStore {
    GLOBAL_RECEIPT_STORE.get_or_init(|| ApprovalReceiptStore::new(default_approval_receipt_path()))
}

impl crate::deployment::DeploymentPolicyStore {
    pub fn issue_approval_receipt(
        &self,
        draft: ApprovalReceiptDraft,
        signer: Option<&AuditSigner>,
        now_ms: i64,
    ) -> Result<ApprovalReceipt, PolicyFailureKind> {
        let policy = self.policy();
        let context = (
            policy.policy_version.clone(),
            policy.tenant_id.clone(),
            policy.device_id.clone(),
        );
        let max_ttl = policy.mcp.max_approval_ttl_secs;
        global_approval_receipt_store().issue(draft, context, max_ttl, signer, now_ms)
    }
}

#[cfg(test)]
impl ApprovalReceipt {
    fn category_ttl_ok(&self) -> bool {
        self.expires_at_ms - self.issued_at_ms <= DEFAULT_MAX_APPROVAL_TTL_SECS as i64 * 1000
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipts_are_signed_expire_and_reject_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let store = ApprovalReceiptStore::new(dir.path().join("receipts.jsonl"));
        let signer = AuditSigner::new("k1", [5u8; 32]);
        let receipt = store
            .issue(
                ApprovalReceiptDraft {
                    session_id: "s1".into(),
                    tool_name: "bash".into(),
                    args_summary: "cargo test".into(),
                    tool_schema_digest: Some("abc".into()),
                    decision: "allow_once".into(),
                    approved_by: "user".into(),
                },
                ("v1".into(), "t1".into(), "d1".into()),
                30,
                Some(&signer),
                crate::deployment::policy_now_ms(),
            )
            .unwrap();
        assert!(receipt.category_ttl_ok());
        let verified = store
            .verify(&receipt.id, Some(&signer), receipt.issued_at_ms + 10)
            .unwrap();
        assert_eq!(verified.tool_name, "bash");
        assert_eq!(
            store.verify(&receipt.id, Some(&signer), receipt.expires_at_ms + 1),
            Err(PolicyFailureKind::ExpiredPolicy)
        );
        // Tampered file record fails signature verification.
        let raw = std::fs::read_to_string(store.path()).unwrap();
        let tampered = raw.replace("cargo test", "rm -rf /");
        std::fs::write(store.path(), tampered).unwrap();
        assert_eq!(
            store.verify(&receipt.id, Some(&signer), receipt.issued_at_ms + 10),
            Err(PolicyFailureKind::InvalidSignature)
        );
    }
}
