//! Shared DTOs, license key parser, and WebSocket close codes for `cnx-relayd`
//! zero-knowledge E2EE cloud relay and billing ledger.

use serde::{Deserialize, Serialize};

/// Default TCP port for `cnx-relayd`.
pub const DEFAULT_RELAYD_PORT: u16 = 8790;

/// RFC 6455 application close code when a paired mobile device token was revoked by Host.
pub const WS_CLOSE_DEVICE_REVOKED: u16 = 4001;

/// RFC 6455 application close code when monthly relay traffic quota or per-frame size cap is exceeded.
pub const WS_CLOSE_QUOTA_EXCEEDED: u16 = 4002;

/// RFC 6455 application close code when the `cnxp_` license is expired or disabled.
pub const WS_CLOSE_LICENSE_EXPIRED: u16 = 4003;

/// RFC 6455 application close code when concurrent host/client slots for the license are full.
pub const WS_CLOSE_CONCURRENCY_EXCEEDED: u16 = 4004;

/// Subscription plan tier for `cnx-relayd`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayTier {
    Trial,
    #[default]
    Pro,
    Team,
}

impl RelayTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Trial => "trial",
            Self::Pro => "pro",
            Self::Team => "team",
        }
    }

    pub fn display_label(&self) -> &'static str {
        match self {
            Self::Trial => "Trial 体验版",
            Self::Pro => "Pro 专业版",
            Self::Team => "Team 团队版",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "trial" | "free" => Self::Trial,
            "team" | "enterprise" => Self::Team,
            _ => Self::Pro,
        }
    }

    /// Default monthly encrypted relay traffic quota in bytes.
    pub fn default_monthly_quota_bytes(&self) -> u64 {
        match self {
            Self::Trial => 50 * 1024 * 1024,       // 50 MiB
            Self::Pro => 5 * 1024 * 1024 * 1024,   // 5 GiB
            Self::Team => 50 * 1024 * 1024 * 1024, // 50 GiB
        }
    }

    /// Default single-frame encrypted WebSocket payload ceiling in bytes.
    /// Trial caps large raw attachments (512 KiB) while Pro/Team allow full 12 MiB multimodal payloads.
    pub fn default_max_frame_bytes(&self) -> usize {
        match self {
            Self::Trial => 512 * 1024,                  // 512 KiB
            Self::Pro | Self::Team => 12 * 1024 * 1024, // 12 MiB
        }
    }

    /// Default maximum simultaneous Desktop Host connections per license.
    pub fn default_max_hosts(&self) -> u32 {
        match self {
            Self::Trial => 1,
            Self::Pro => 2,
            Self::Team => 10,
        }
    }

    /// Default maximum simultaneous Mobile PWA client connections per room.
    pub fn default_max_clients(&self) -> u32 {
        match self {
            Self::Trial => 1,
            Self::Pro => 4,
            Self::Team => 16,
        }
    }
}

/// Real-time license quota and room binding snapshot returned by `GET /v1/quota`
/// and pushed to the Desktop Host over `/v1/host` control frames.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayQuotaSnapshot {
    pub key_id: String,
    pub tier: RelayTier,
    pub room_slug: String,
    pub monthly_quota_bytes: u64,
    pub used_bytes: u64,
    pub max_frame_bytes: usize,
    pub expires_at: u64,
    pub max_hosts: u32,
    pub max_clients: u32,
}

impl RelayQuotaSnapshot {
    pub fn remaining_bytes(&self) -> u64 {
        self.monthly_quota_bytes.saturating_sub(self.used_bytes)
    }

    pub fn usage_ratio(&self) -> f32 {
        if self.monthly_quota_bytes == 0 {
            return 1.0;
        }
        ((self.used_bytes as f64) / (self.monthly_quota_bytes as f64)).clamp(0.0, 1.0) as f32
    }

    pub fn is_expired(&self, now_secs: u64) -> bool {
        self.expires_at > 0 && now_secs >= self.expires_at
    }
}

/// Admin webhook request body for `POST /admin/v1/licenses/issue`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IssueLicenseRequest {
    #[serde(default)]
    pub tier: RelayTier,
    /// Validity duration in days from issuance (defaults to 30 days if omitted and `expires_at` is None).
    #[serde(default)]
    pub duration_days: Option<u32>,
    /// Explicit Unix timestamp expiration override.
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// Optional custom fixed `room_slug` (auto-generated if omitted).
    #[serde(default)]
    pub room_slug: Option<String>,
    /// Optional monthly byte quota override (defaults to `tier.default_monthly_quota_bytes()`).
    #[serde(default)]
    pub monthly_quota_bytes: Option<u64>,
    /// Optional single-frame byte ceiling override (defaults to `tier.default_max_frame_bytes()`).
    #[serde(default)]
    pub max_frame_bytes: Option<usize>,
    /// Optional max concurrent hosts override.
    #[serde(default)]
    pub max_hosts: Option<u32>,
    /// Optional max concurrent mobile clients override.
    #[serde(default)]
    pub max_clients: Option<u32>,
    /// Optional payment provider order/subscription reference (Stripe / LemonSqueezy / WeChat / Alipay / Mianbaoduo).
    #[serde(default)]
    pub external_ref: Option<String>,
}

/// Admin webhook response body for `POST /admin/v1/licenses/issue`.
/// The plaintext `license_key` (`cnxp_{key_id}_{secret}`) is returned ONLY once at issuance;
/// the server stores only its SHA-256 hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueLicenseResponse {
    pub license_key: String,
    pub quota: RelayQuotaSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ref: Option<String>,
}

/// Admin webhook request body for `POST /admin/v1/licenses/renew`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RenewLicenseRequest {
    /// Target `key_id` (the middle segment of `cnxp_{key_id}_{secret}`).
    #[serde(default)]
    pub key_id: Option<String>,
    /// Alternative lookup by fixed `room_slug`.
    #[serde(default)]
    pub room_slug: Option<String>,
    /// Alternative lookup by payment provider `external_ref`.
    #[serde(default)]
    pub external_ref: Option<String>,
    /// Days to add onto `max(now, current_expires_at)` (defaults to 30 if `expires_at` is omitted).
    #[serde(default)]
    pub add_days: Option<u32>,
    /// Explicit Unix timestamp expiration override.
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// Whether to reset `used_bytes` back to 0 for the new billing cycle (defaults to `true`).
    #[serde(default = "default_true")]
    pub reset_used_bytes: bool,
    /// Optional plan tier change (e.g., upgrading Trial -> Pro).
    #[serde(default)]
    pub tier: Option<RelayTier>,
    /// Optional monthly quota override.
    #[serde(default)]
    pub monthly_quota_bytes: Option<u64>,
    /// Optional single-frame cap override.
    #[serde(default)]
    pub max_frame_bytes: Option<usize>,
}

fn default_true() -> bool {
    true
}

/// Admin webhook response body for `POST /admin/v1/licenses/renew`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenewLicenseResponse {
    pub quota: RelayQuotaSnapshot,
}

/// Control messages exchanged as UTF-8 JSON Text WebSocket frames between `cnx-relayd`
/// and the Desktop Host on `/v1/host` (never carries any user prompt, code, or media).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayHostControlMsg {
    RelayWelcome { quota: RelayQuotaSnapshot },
    QuotaSync { quota: RelayQuotaSnapshot },
    ClientJoined { client_id: u64 },
    ClientLeft { client_id: u64 },
}

/// Parses a `cnxp_{key_id}_{secret}` license key into `(key_id, secret)`.
pub fn parse_cnxp_license_key(raw: &str) -> Option<(&str, &str)> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("cnxp_")?;
    let (key_id, secret) = rest.split_once('_')?;
    if key_id.len() < 4
        || key_id.len() > 32
        || secret.len() < 12
        || secret.len() > 96
        || !key_id.bytes().all(|b| b.is_ascii_alphanumeric())
        || !secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some((key_id, secret))
}

/// Formats a byte count into a compact human-readable string (`12.4 MB`, `5.00 GB`).
pub fn format_relay_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cnxp_license_key_and_computes_tier_defaults() {
        let (kid, sec) =
            parse_cnxp_license_key("  cnxp_a1b2c3d4_SecretTokenValue123456  ").expect("valid key");
        assert_eq!(kid, "a1b2c3d4");
        assert_eq!(sec, "SecretTokenValue123456");

        assert!(parse_cnxp_license_key("cnxr_wrongprefix_123456789012").is_none());
        assert!(parse_cnxp_license_key("cnxp_ab_short").is_none());

        assert_eq!(RelayTier::Trial.default_max_frame_bytes(), 512 * 1024);
        assert_eq!(
            RelayTier::Pro.default_monthly_quota_bytes(),
            5 * 1024 * 1024 * 1024
        );
        assert_eq!(format_relay_bytes(5 * 1024 * 1024 * 1024), "5.00 GB");
    }
}
