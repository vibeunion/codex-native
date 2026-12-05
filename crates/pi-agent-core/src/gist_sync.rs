use crate::proxy::ProxyConfig;
use crate::session::Session;
use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use pbkdf2::pbkdf2_hmac;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const SYNC_PBKDF2_ITERS: u32 = 100_000;
pub const GIST_MANIFEST_FILE: &str = "codex-native-manifest.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GistSyncConfig {
    pub enabled: bool,
    pub gist_id: String,
    pub auto_sync: bool,
    pub poll_interval_secs: u64,
    pub device_id: String,
    pub last_etag: Option<String>,
    pub last_synced_at: Option<u64>,
    pub sync_images: bool,
}

impl Default for GistSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            gist_id: String::new(),
            auto_sync: true,
            poll_interval_secs: 45,
            device_id: default_device_id(),
            last_etag: None,
            last_synced_at: None,
            sync_images: false,
        }
    }
}

fn default_device_id() -> String {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "desktop".into());
    format!("dev-{}", host.chars().take(24).collect::<String>())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSyncMeta {
    pub session_id: String,
    pub title: String,
    pub updated_at: i64,
    pub message_count: usize,
    pub filename: String,
    pub project_hash: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GistSyncManifest {
    pub schema_version: u32,
    pub updated_at: u64,
    pub last_device: String,
    pub sessions: Vec<SessionSyncMeta>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct EncryptedEnvelope {
    version: u32,
    kdf: String,
    iterations: u32,
    salt: String,
    iv: String,
    ciphertext: String,
    compressed: bool,
}

pub fn encrypt_payload_e2e(plaintext: &[u8], passphrase: &str) -> Result<String> {
    anyhow::ensure!(
        !passphrase.is_empty(),
        "Gist sync passphrase must not be empty"
    );
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(plaintext)?;
    let compressed = encoder.finish()?;

    let mut salt = [0u8; 16];
    let mut iv = [0u8; 12];
    rand::rng().fill_bytes(&mut salt);
    rand::rng().fill_bytes(&mut iv);

    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(passphrase.as_bytes(), &salt, SYNC_PBKDF2_ITERS, &mut key);
    let cipher = Aes256Gcm::new_from_slice(&key).context("create AES-256-GCM cipher")?;
    let nonce = Nonce::from(iv);
    let ciphertext = cipher
        .encrypt(&nonce, compressed.as_slice())
        .map_err(|err| anyhow::anyhow!("E2E encrypt failed: {err}"))?;

    let envelope = EncryptedEnvelope {
        version: 1,
        kdf: "pbkdf2-sha256".into(),
        iterations: SYNC_PBKDF2_ITERS,
        salt: B64.encode(salt),
        iv: B64.encode(iv),
        ciphertext: B64.encode(ciphertext),
        compressed: true,
    };
    Ok(serde_json::to_string_pretty(&envelope)?)
}

pub fn decrypt_payload_e2e(envelope_json: &str, passphrase: &str) -> Result<Vec<u8>> {
    anyhow::ensure!(
        !passphrase.is_empty(),
        "Gist sync passphrase must not be empty"
    );
    let env: EncryptedEnvelope =
        serde_json::from_str(envelope_json).context("Invalid E2E encrypted envelope")?;
    let salt = B64.decode(&env.salt).context("Invalid E2E salt")?;
    let iv = B64.decode(&env.iv).context("Invalid E2E iv")?;
    let ciphertext = B64.decode(&env.ciphertext).context("Invalid E2E ciphertext")?;

    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(
        passphrase.as_bytes(),
        &salt,
        env.iterations.max(10_000),
        &mut key,
    );
    let cipher = Aes256Gcm::new_from_slice(&key).context("create AES-256-GCM cipher")?;
    let nonce = Nonce::try_from(iv.as_slice()).context("Invalid E2E IV length")?;
    let decrypted = cipher
        .decrypt(&nonce, ciphertext.as_slice())
        .map_err(|_| anyhow::anyhow!("Decryption failed (wrong passphrase or corrupted Gist data)"))?;

    if env.compressed {
        let mut decoder = GzDecoder::new(decrypted.as_slice());
        let mut out = Vec::new();
        decoder.read_to_end(&mut out)?;
        Ok(out)
    } else {
        Ok(decrypted)
    }
}

pub fn resolve_github_token(explicit_token: Option<&str>, proxy: &ProxyConfig) -> Result<String> {
    if let Some(tok) = explicit_token.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(tok.to_string());
    }
    let mut cmd = Command::new("gh");
    cmd.args(["auth", "token"]);
    proxy.apply_to_command(&mut cmd);
    let out = cmd
        .output()
        .context("Failed to execute `gh auth token` (configure a GitHub Token or run `gh auth login`)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "No GitHub token available (`gh auth token` failed: {}). Enter a PAT with `gist` scope or sign in via `gh auth login`.",
            if err.is_empty() { "not authenticated" } else { &err }
        );
    }
    let tok = String::from_utf8_lossy(&out.stdout).trim().to_string();
    anyhow::ensure!(!tok.is_empty(), "`gh auth token` returned an empty token");
    Ok(tok)
}

fn sanitize_session_for_sync(mut session: Session, include_images: bool) -> Session {
    session.raw_events.clear();
    if !include_images {
        for msg in &mut session.messages {
            msg.images = None;
            if let Some(tr) = &mut msg.tool_result {
                tr.images.clear();
            }
        }
    }
    session
}

fn session_filename(session_id: &str) -> String {
    let clean: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("session-{clean}.enc")
}

fn hash_project_key(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[derive(Clone, Debug)]
pub struct GistPushResult {
    pub gist_id: String,
    pub html_url: String,
    pub etag: Option<String>,
    pub pushed_sessions: usize,
    pub synced_at: u64,
}

#[derive(Clone, Debug)]
pub enum GistPullOutcome {
    NotModified { etag: Option<String> },
    Updated {
        manifest: GistSyncManifest,
        sessions: Vec<Session>,
        etag: Option<String>,
        synced_at: u64,
    },
}

pub fn merge_synced_sessions(
    local: &HashMap<String, Session>,
    remote: Vec<Session>,
) -> (Vec<Session>, usize) {
    let mut updated = Vec::new();
    for r in remote {
        if r.messages.is_empty() {
            continue;
        }
        let take_remote = match local.get(&r.id) {
            None => true,
            Some(l) => r.updated_at > l.updated_at,
        };
        if take_remote {
            updated.push(r);
        }
    }
    let count = updated.len();
    (updated, count)
}

pub async fn push_sessions_to_gist(
    config: &GistSyncConfig,
    token: &str,
    passphrase: &str,
    project_key: &str,
    sessions: &[Session],
    proxy: &ProxyConfig,
) -> Result<GistPushResult> {
    let client = proxy.build_reqwest_client(45)?;
    let api_base = proxy.github_api_base();
    let proj_hash = hash_project_key(project_key);
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let non_empty: Vec<Session> = sessions
        .iter()
        .filter(|s| !s.messages.is_empty())
        .take(50)
        .cloned()
        .map(|s| sanitize_session_for_sync(s, config.sync_images))
        .collect();

    let mut files_map = serde_json::Map::new();
    let mut manifest_items = Vec::with_capacity(non_empty.len());
    for s in &non_empty {
        let fname = session_filename(&s.id);
        let serialized = serde_json::to_vec(s)?;
        let enc = encrypt_payload_e2e(&serialized, passphrase)?;
        files_map.insert(fname.clone(), json!({ "content": enc }));
        manifest_items.push(SessionSyncMeta {
            session_id: s.id.clone(),
            title: s.title.clone(),
            updated_at: s.updated_at,
            message_count: s.messages.len(),
            filename: fname,
            project_hash: proj_hash.clone(),
        });
    }

    let manifest = GistSyncManifest {
        schema_version: 1,
        updated_at: now_secs,
        last_device: config.device_id.clone(),
        sessions: manifest_items,
    };
    files_map.insert(
        GIST_MANIFEST_FILE.into(),
        json!({ "content": serde_json::to_string_pretty(&manifest)? }),
    );

    let trimmed_id = config.gist_id.trim();
    let (method, url, body) = if trimmed_id.is_empty() {
        (
            reqwest::Method::POST,
            format!("{api_base}/gists"),
            json!({
                "description": "Codex Native E2E Encrypted Session Sync",
                "public": false,
                "files": files_map,
            }),
        )
    } else {
        (
            reqwest::Method::PATCH,
            format!("{api_base}/gists/{trimmed_id}"),
            json!({
                "files": files_map,
            }),
        )
    };

    let resp = client
        .request(method, &url)
        .header("Authorization", format!("Bearer {}", token.trim()))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&body)
        .send()
        .await
        .context("GitHub Gist push request failed")?;

    let status = resp.status();
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let resp_text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!(
            "GitHub Gist push returned {status}: {}",
            resp_text.chars().take(240).collect::<String>()
        );
    }
    let parsed: Value = serde_json::from_str(&resp_text).unwrap_or_default();
    let gist_id = parsed
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or(trimmed_id)
        .to_string();
    let html_url = parsed
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    Ok(GistPushResult {
        gist_id,
        html_url,
        etag,
        pushed_sessions: non_empty.len(),
        synced_at: now_secs,
    })
}

pub async fn pull_sessions_from_gist(
    config: &GistSyncConfig,
    token: &str,
    passphrase: &str,
    proxy: &ProxyConfig,
) -> Result<GistPullOutcome> {
    let gist_id = config.gist_id.trim();
    anyhow::ensure!(!gist_id.is_empty(), "Gist ID is required to pull synced sessions");

    let client = proxy.build_reqwest_client(45)?;
    let api_base = proxy.github_api_base();
    let url = format!("{api_base}/gists/{gist_id}");
    let mut req = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", token.trim()))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(etag) = config.last_etag.as_deref().filter(|s| !s.is_empty()) {
        req = req.header("If-None-Match", etag);
    }

    let resp = req
        .send()
        .await
        .context("GitHub Gist pull request failed")?;
    let status = resp.status();
    let new_etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(GistPullOutcome::NotModified {
            etag: new_etag.or_else(|| config.last_etag.clone()),
        });
    }
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!(
            "GitHub Gist pull returned {status}: {}",
            body.chars().take(240).collect::<String>()
        );
    }
    let parsed: Value = serde_json::from_str(&body).context("Invalid Gist JSON response")?;
    let files = parsed
        .get("files")
        .and_then(|v| v.as_object())
        .ok_or_else(|| anyhow::anyhow!("Gist response missing 'files'"))?;

    let manifest = files
        .get(GIST_MANIFEST_FILE)
        .and_then(|f| f.get("content"))
        .and_then(|v| v.as_str())
        .and_then(|raw| serde_json::from_str::<GistSyncManifest>(raw).ok())
        .unwrap_or_default();

    let mut decoded_sessions = Vec::new();
    for (fname, file_obj) in files {
        if !fname.starts_with("session-") || !fname.ends_with(".enc") {
            continue;
        }
        let Some(content) = file_obj.get("content").and_then(|v| v.as_str()) else {
            continue;
        };
        let bytes = decrypt_payload_e2e(content, passphrase)?;
        if let Ok(sess) = serde_json::from_slice::<Session>(&bytes) {
            decoded_sessions.push(sess);
        }
    }

    let synced_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok(GistPullOutcome::Updated {
        manifest,
        sessions: decoded_sessions,
        etag: new_etag,
        synced_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Message;

    #[test]
    fn e2e_encrypt_decrypt_roundtrips_and_rejects_wrong_passphrase() {
        let mut s = Session::new("s1", "Encrypted Sync");
        s.messages.push(Message::user("hello sync"));
        let raw = serde_json::to_vec(&s).unwrap();
        let env = encrypt_payload_e2e(&raw, "correct-horse-battery").unwrap();
        assert!(!env.contains("hello sync"));

        let dec = decrypt_payload_e2e(&env, "correct-horse-battery").unwrap();
        let restored: Session = serde_json::from_slice(&dec).unwrap();
        assert_eq!(restored.id, "s1");
        assert_eq!(restored.messages[0].content, "hello sync");

        assert!(decrypt_payload_e2e(&env, "wrong-pass").is_err());
    }

    #[test]
    fn merge_synced_sessions_keeps_newer_timestamps() {
        let mut s_old = Session::new("s1", "Old Local");
        s_old.updated_at = 100;
        s_old.messages.push(Message::user("old"));
        let mut s_keep = Session::new("s2", "Newer Local");
        s_keep.updated_at = 500;
        s_keep.messages.push(Message::user("local newer"));

        let mut local = HashMap::new();
        local.insert("s1".into(), s_old);
        local.insert("s2".into(), s_keep);

        let mut r1 = Session::new("s1", "Newer Remote");
        r1.updated_at = 200;
        r1.messages.push(Message::user("updated remote"));
        let mut r2 = Session::new("s2", "Older Remote");
        r2.updated_at = 300;
        r2.messages.push(Message::user("stale remote"));
        let mut r3 = Session::new("s3", "Brand New Remote");
        r3.updated_at = 50;
        r3.messages.push(Message::user("new remote"));

        let (merged, count) = merge_synced_sessions(&local, vec![r1, r2, r3]);
        assert_eq!(count, 2);
        assert!(merged.iter().any(|s| s.id == "s1" && s.title == "Newer Remote"));
        assert!(merged.iter().any(|s| s.id == "s3"));
        assert!(!merged.iter().any(|s| s.id == "s2"));
    }
}
