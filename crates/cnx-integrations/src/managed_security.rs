//! Managed daemon update pinning and plugin archive digest verification helpers.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DaemonUpdatePolicy {
    #[default]
    AllowAutoUpdate,
    PinnedVersion {
        version: String,
    },
    AdminDisabled,
}

impl DaemonUpdatePolicy {
    pub fn allows_update_to(&self, target_version: &str) -> bool {
        match self {
            Self::AllowAutoUpdate => true,
            Self::PinnedVersion { version } => version.trim() == target_version.trim(),
            Self::AdminDisabled => false,
        }
    }
}

/// Computes lowercase hex SHA-256 digest for a plugin archive payload.
pub fn compute_archive_sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Verifies a plugin archive against an expected lowercase SHA-256 digest in constant time.
pub fn verify_plugin_archive_digest(bytes: &[u8], expected_sha256_hex: &str) -> bool {
    let actual = compute_archive_sha256_hex(bytes);
    let expected = expected_sha256_hex.trim().to_ascii_lowercase();
    if actual.len() != expected.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in actual.bytes().zip(expected.bytes()) {
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_daemon_update_policy() {
        assert!(DaemonUpdatePolicy::AllowAutoUpdate.allows_update_to("2.0.0"));
        assert!(!DaemonUpdatePolicy::AdminDisabled.allows_update_to("2.0.0"));
        let pinned = DaemonUpdatePolicy::PinnedVersion {
            version: "1.9.4".into(),
        };
        assert!(pinned.allows_update_to("1.9.4"));
        assert!(!pinned.allows_update_to("2.0.0"));
    }

    #[test]
    fn verifies_plugin_archive_digest() {
        let payload = b"plugin-archive-bytes";
        let digest = compute_archive_sha256_hex(payload);
        assert!(verify_plugin_archive_digest(payload, &digest));
        assert!(verify_plugin_archive_digest(
            payload,
            &digest.to_ascii_uppercase()
        ));
        assert!(!verify_plugin_archive_digest(b"tampered", &digest));
    }
}
