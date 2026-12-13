//! End-to-end encrypted WebSocket channel state and URL routing helpers for `cnx-relayd`.
//!
//! - Wire frame format matches WebCrypto `crypto.subtle` (`AES-GCM`, 96-bit IV, 128-bit Tag):
//!   `[12B Nonce || Ciphertext || 16B Tag]`.
//! - Host <-> Relay binary frames prepend an 8-byte big-endian `client_id: u64` routing header:
//!   `[8B client_id_be || 12B Nonce || Ciphertext || 16B Tag]`.

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{bail, Context, Result};
use base64::Engine as _;
use rand::Rng as _;
use sha2::{Digest as _, Sha256};
use std::path::{Path, PathBuf};

pub const E2EE_KEY_LEN: usize = 32;
pub const E2EE_NONCE_LEN: usize = 12;
pub const E2EE_TAG_LEN: usize = 16;
pub const MIN_E2EE_FRAME_LEN: usize = E2EE_NONCE_LEN + E2EE_TAG_LEN;
pub const ROUTED_CLIENT_ID_LEN: usize = 8;

#[derive(Clone)]
pub struct RelayE2eeKey {
    raw: [u8; E2EE_KEY_LEN],
}

impl std::fmt::Debug for RelayE2eeKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayE2eeKey")
            .field("fingerprint", &self.fingerprint_short())
            .finish()
    }
}

pub fn default_relay_e2ee_key_path() -> PathBuf {
    super::default_remote_devices_path()
        .with_file_name("relay_e2ee")
        .with_extension("key")
}

impl RelayE2eeKey {
    pub fn generate() -> Self {
        let mut raw = [0u8; E2EE_KEY_LEN];
        rand::rng().fill_bytes(&mut raw);
        Self { raw }
    }

    pub fn from_raw_bytes(raw: [u8; E2EE_KEY_LEN]) -> Self {
        Self { raw }
    }

    pub fn as_bytes(&self) -> &[u8; E2EE_KEY_LEN] {
        &self.raw
    }

    pub fn to_base64url(&self) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(self.raw)
    }

    pub fn from_base64url(encoded: &str) -> Result<Self> {
        let clean = encoded.trim();
        let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(clean.as_bytes())
            .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(clean.as_bytes()))
            .context("Invalid Base64URL E2EE channel key")?;
        anyhow::ensure!(
            decoded.len() == E2EE_KEY_LEN,
            "E2EE channel key must be {E2EE_KEY_LEN} bytes (got {})",
            decoded.len()
        );
        let mut raw = [0u8; E2EE_KEY_LEN];
        raw.copy_from_slice(&decoded);
        Ok(Self { raw })
    }

    pub fn fingerprint_short(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.raw);
        let digest = hasher.finalize();
        digest[..6].iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn load_or_create(path: &Path) -> Result<Self> {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(existing) = Self::from_base64url(&text) {
                super::restrict_owner_only_permissions(path);
                return Ok(existing);
            }
        }
        Self::rotate_and_save(path)
    }

    pub fn rotate_and_save(path: &Path) -> Result<Self> {
        let next = Self::generate();
        super::write_text_owner_only(path, &format!("{}\n", next.to_base64url()))?;
        Ok(next)
    }

    pub fn encrypt_frame(&self, ws_message: &[u8]) -> Result<Vec<u8>> {
        let cipher = Aes256Gcm::new_from_slice(&self.raw)
            .map_err(|_| anyhow::anyhow!("Failed to initialize AES-256-GCM"))?;
        let mut iv = [0u8; E2EE_NONCE_LEN];
        rand::rng().fill_bytes(&mut iv);
        let nonce = Nonce::from(iv);
        let sealed = cipher
            .encrypt(&nonce, ws_message)
            .map_err(|_| anyhow::anyhow!("WebSocket frame sealing failed"))?;
        let mut frame = Vec::with_capacity(E2EE_NONCE_LEN + sealed.len());
        frame.extend_from_slice(&iv);
        frame.extend_from_slice(&sealed);
        Ok(frame)
    }

    pub fn decrypt_frame(&self, frame: &[u8]) -> Result<Vec<u8>> {
        if frame.len() < MIN_E2EE_FRAME_LEN {
            bail!(
                "WebSocket E2EE frame too short ({} bytes < {MIN_E2EE_FRAME_LEN})",
                frame.len()
            );
        }
        let cipher = Aes256Gcm::new_from_slice(&self.raw)
            .map_err(|_| anyhow::anyhow!("Failed to initialize AES-256-GCM"))?;
        let mut iv = [0u8; E2EE_NONCE_LEN];
        iv.copy_from_slice(&frame[..E2EE_NONCE_LEN]);
        let nonce = Nonce::from(iv);
        cipher
            .decrypt(&nonce, &frame[E2EE_NONCE_LEN..])
            .map_err(|_| anyhow::anyhow!("WebSocket E2EE authentication tag mismatch"))
    }
}

pub fn pack_routed_e2ee_frame(client_id: u64, e2ee_frame: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ROUTED_CLIENT_ID_LEN + e2ee_frame.len());
    out.extend_from_slice(&client_id.to_be_bytes());
    out.extend_from_slice(e2ee_frame);
    out
}

pub fn unpack_routed_e2ee_frame(buf: &[u8]) -> Result<(u64, &[u8])> {
    if buf.len() < ROUTED_CLIENT_ID_LEN + MIN_E2EE_FRAME_LEN {
        bail!("Routed E2EE binary frame too short ({} bytes)", buf.len());
    }
    let mut id_bytes = [0u8; ROUTED_CLIENT_ID_LEN];
    id_bytes.copy_from_slice(&buf[..ROUTED_CLIENT_ID_LEN]);
    let client_id = u64::from_be_bytes(id_bytes);
    Ok((client_id, &buf[ROUTED_CLIENT_ID_LEN..]))
}

pub fn normalize_relay_web_origin(endpoint: &str) -> Option<String> {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return None;
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else if trimmed.starts_with("localhost")
        || trimmed.starts_with("127.0.0.1")
        || trimmed.starts_with("[::1]")
    {
        format!("http://{trimmed}")
    } else {
        format!("https://{trimmed}")
    };
    let mut parsed = url::Url::parse(&with_scheme).ok()?;
    match parsed.scheme() {
        "wss" => {
            let _ = parsed.set_scheme("https");
        }
        "ws" => {
            let _ = parsed.set_scheme("http");
        }
        "http" | "https" => {}
        _ => return None,
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    let clean_path = parsed
        .path()
        .trim_end_matches('/')
        .trim_end_matches("/v1/host")
        .trim_end_matches("/v1/client")
        .trim_end_matches('/')
        .to_string();
    parsed.set_path(if clean_path.is_empty() {
        "/"
    } else {
        &clean_path
    });
    Some(parsed.as_str().trim_end_matches('/').to_string())
}

pub fn normalize_relay_host_ws_url(endpoint: &str) -> Option<url::Url> {
    let web_origin = normalize_relay_web_origin(endpoint)?;
    let mut parsed = url::Url::parse(&web_origin).ok()?;
    match parsed.scheme() {
        "https" => {
            let _ = parsed.set_scheme("wss");
        }
        "http" => {
            let _ = parsed.set_scheme("ws");
        }
        _ => return None,
    }
    let base_path = parsed.path().trim_end_matches('/');
    parsed.set_path(&format!("{base_path}/v1/host"));
    Some(parsed)
}

pub fn build_relay_pairing_url(
    relay_endpoint: &str,
    room_slug: &str,
    key: &RelayE2eeKey,
    pair_nonce: &str,
) -> Option<String> {
    let origin = normalize_relay_web_origin(relay_endpoint)?;
    let room = room_slug.trim();
    let nonce = pair_nonce.trim();
    if room.is_empty() || nonce.is_empty() {
        return None;
    }
    let fragment_secret = key.to_base64url();
    let mut parts = String::with_capacity(origin.len() + room.len() + fragment_secret.len() + 32);
    parts.push_str(&origin);
    parts.push_str("/#room=");
    parts.push_str(room);
    parts.push_str("&k=");
    parts.push_str(&fragment_secret);
    parts.push_str("&pair=");
    parts.push_str(nonce);
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_0600_channel_key_and_roundtrips_aes256_gcm_ws_frames() {
        assert!(default_relay_e2ee_key_path()
            .to_string_lossy()
            .ends_with("relay_e2ee.key"));

        let dir = tempfile::tempdir().unwrap();
        let store_path = dir.path().join("relay_channel_secret");
        let k1 = RelayE2eeKey::load_or_create(&store_path).unwrap();
        let k2 = RelayE2eeKey::load_or_create(&store_path).unwrap();
        assert_eq!(k1.to_base64url(), k2.to_base64url());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&store_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let sample = br#"{"op":"snapshot","host":"macbook"}"#;
        let frame = k1.encrypt_frame(sample).unwrap();
        assert_eq!(frame.len(), 12 + sample.len() + 16);

        let routed = pack_routed_e2ee_frame(42, &frame);
        let (cid, extracted) = unpack_routed_e2ee_frame(&routed).unwrap();
        assert_eq!(cid, 42);
        let plain = k2.decrypt_frame(extracted).unwrap();
        assert_eq!(plain, sample);

        let mut altered = frame.clone();
        let last = altered.len() - 1;
        altered[last] ^= 0x01;
        assert!(k2.decrypt_frame(&altered).is_err());

        let k3 = RelayE2eeKey::rotate_and_save(&store_path).unwrap();
        assert_ne!(k1.to_base64url(), k3.to_base64url());
        assert!(k3.decrypt_frame(&frame).is_err());
    }

    #[test]
    fn builds_fragment_only_pairing_url_and_normalizes_ws_schemes() {
        let key = RelayE2eeKey::from_raw_bytes([7u8; 32]);
        let url = build_relay_pairing_url(
            "ws://localhost:8790/v1/host",
            "rm-8899aa",
            &key,
            "PAIRNONCE123",
        )
        .unwrap();
        assert!(url.starts_with("http://localhost:8790/#room=rm-8899aa&k="));
        assert!(url.ends_with("&pair=PAIRNONCE123"));

        let ws_url = normalize_relay_host_ws_url("http://localhost:8790").unwrap();
        assert_eq!(ws_url.as_str(), "ws://localhost:8790/v1/host");
    }
}
