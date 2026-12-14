//! OS-native Keychain-backed master key & AES-256-GCM credential envelope.
//!
//! Uses system keychain tools cleanly without introducing native C/Rust crate dependencies:
//! - macOS: `/usr/bin/security`
//! - Linux: `secret-tool` (libsecret)
//! - Windows: PowerShell `[System.Security.Cryptography.ProtectedData]` DPAPI file
//!
//! Gracefully falls back to `LocalFile0600` if no interactive keychain is available.

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::process::{Command, Stdio};

const KEYCHAIN_SERVICE: &str = "codex-native.master-key";
const KEYCHAIN_ACCOUNT: &str = "default";

static CACHED_MASTER_KEY: std::sync::Mutex<Option<[u8; 32]>> = std::sync::Mutex::new(None);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialProtectionLevel {
    OsKeychainAes256Gcm,
    LocalFile0600,
}

impl CredentialProtectionLevel {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::OsKeychainAes256Gcm => "OS 原生钥匙串 + AES-256-GCM 加密",
            Self::LocalFile0600 => "本地 0600 权限文件（降级兼容）",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::OsKeychainAes256Gcm => "OS Keychain + AES-256-GCM Encrypted",
            Self::LocalFile0600 => "Local 0600 File (Fallback)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SealedCredentialEnvelope {
    pub version: u32,
    pub cipher: String,
    pub nonce: String,
    pub ciphertext: String,
}

pub fn seal_json_payload(plaintext: &[u8], key: &[u8; 32]) -> Result<Vec<u8>> {
    let mut iv = [0u8; 12];
    rand::rng().fill_bytes(&mut iv);
    let cipher = Aes256Gcm::new_from_slice(key).context("create AES-256-GCM credential cipher")?;
    let nonce = Nonce::from(iv);
    let ciphertext = cipher
        .encrypt(&nonce, plaintext)
        .map_err(|err| anyhow::anyhow!("Failed to encrypt credential store: {err}"))?;
    let env = SealedCredentialEnvelope {
        version: 2,
        cipher: "aes-256-gcm".to_string(),
        nonce: B64.encode(iv),
        ciphertext: B64.encode(ciphertext),
    };
    Ok(serde_json::to_vec_pretty(&env)?)
}

/// Attempts to unwrap a v2 encrypted credential envelope.
/// Returns `Ok(None)` when `raw` is not a v2 envelope (allowing v1 plaintext JSON fallback).
pub fn open_json_payload(raw: &[u8], key: &[u8; 32]) -> Result<Option<Vec<u8>>> {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(raw) else {
        return Ok(None);
    };
    if val.get("version").and_then(|v| v.as_u64()) != Some(2)
        || val.get("cipher").and_then(|v| v.as_str()) != Some("aes-256-gcm")
    {
        return Ok(None);
    }
    let env: SealedCredentialEnvelope =
        serde_json::from_value(val).context("Invalid v2 encrypted credential envelope")?;
    let iv = B64.decode(&env.nonce).context("Invalid credential nonce")?;
    let ciphertext = B64
        .decode(&env.ciphertext)
        .context("Invalid credential ciphertext")?;
    let cipher = Aes256Gcm::new_from_slice(key).context("create AES-256-GCM credential cipher")?;
    let nonce = Nonce::try_from(iv.as_slice()).context("Invalid credential nonce length")?;
    let plaintext = cipher.decrypt(&nonce, ciphertext.as_slice()).map_err(|_| {
        anyhow::anyhow!("Failed to decrypt credential store (wrong OS keychain key)")
    })?;
    Ok(Some(plaintext))
}

pub fn is_sealed_v2_bytes(raw: &[u8]) -> bool {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(raw) else {
        return false;
    };
    val.get("version").and_then(|v| v.as_u64()) == Some(2)
        && val.get("cipher").and_then(|v| v.as_str()) == Some("aes-256-gcm")
}

fn decode_key_b64(raw: &str) -> Option<[u8; 32]> {
    let bytes = B64.decode(raw.trim()).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Some(key)
}

fn run_keychain_cmd_bounded(
    mut cmd: Command,
    stdin_bytes: Option<&[u8]>,
    label: &str,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    use std::io::{Read, Write};
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.stdin(if stdin_bytes.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to execute {label}"))?;
    if let Some(bytes) = stdin_bytes {
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(bytes)?;
        }
    }
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let drain = |pipe: Option<std::process::ChildStdout>, max: usize| {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut p) = pipe {
                let mut buf = [0u8; 4096];
                while let Ok(n) = p.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let take = n.min(max.saturating_sub(out.len()));
                    out.extend_from_slice(&buf[..take]);
                }
            }
            out
        })
    };
    let out_h = drain(stdout_pipe, 64 * 1024);
    let err_h = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(mut p) = stderr_pipe {
            let mut buf = [0u8; 4096];
            while let Ok(n) = p.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let take = n.min((64 * 1024usize).saturating_sub(out.len()));
                out.extend_from_slice(&buf[..take]);
            }
        }
        out
    });

    let started = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if started.elapsed() >= std::time::Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_h.join();
            let _ = err_h.join();
            bail!("{label} timed out after 10s");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let stdout = out_h.join().unwrap_or_default();
    let stderr = err_h.join().unwrap_or_default();
    Ok((status, stdout, stderr))
}

#[cfg(target_os = "macos")]
fn platform_read_or_store_key(create_if_missing: bool) -> Result<Option<[u8; 32]>> {
    let mut read_cmd = Command::new("/usr/bin/security");
    read_cmd.args([
        "find-generic-password",
        "-s",
        KEYCHAIN_SERVICE,
        "-a",
        KEYCHAIN_ACCOUNT,
        "-w",
    ]);
    let (read_status, read_stdout, read_stderr) =
        run_keychain_cmd_bounded(read_cmd, None, "/usr/bin/security")?;
    if read_status.success() {
        let s = String::from_utf8_lossy(&read_stdout);
        return decode_key_b64(&s).map(Some).context(
            "Existing macOS Keychain master key is invalid/corrupted; refusing to overwrite",
        );
    }
    let stderr_lower = String::from_utf8_lossy(&read_stderr).to_ascii_lowercase();
    let is_missing = read_status.code() == Some(44)
        || stderr_lower.contains("could not be found")
        || stderr_lower.contains("secitemnotfound");
    if !is_missing {
        bail!(
            "macOS Keychain lookup failed (status {:?}): {}",
            read_status.code(),
            String::from_utf8_lossy(&read_stderr).trim()
        );
    }
    if !create_if_missing {
        return Ok(None);
    }
    let mut key = [0u8; 32];
    rand::rng().fill_bytes(&mut key);
    let b64 = B64.encode(key);
    let line = format!(
        "add-generic-password -s \"{KEYCHAIN_SERVICE}\" -a \"{KEYCHAIN_ACCOUNT}\" -w \"{b64}\"\n"
    );
    let mut add_cmd = Command::new("/usr/bin/security");
    add_cmd.arg("-i");
    let (add_status, _, add_stderr) =
        run_keychain_cmd_bounded(add_cmd, Some(line.as_bytes()), "/usr/bin/security -i")?;
    if !add_status.success() {
        bail!(
            "macOS Keychain rejected master key storage: {}",
            String::from_utf8_lossy(&add_stderr).trim()
        );
    }
    Ok(Some(key))
}

#[cfg(target_os = "linux")]
fn platform_read_or_store_key(create_if_missing: bool) -> Result<Option<[u8; 32]>> {
    let mut read_cmd = Command::new("secret-tool");
    read_cmd.args([
        "lookup",
        "service",
        KEYCHAIN_SERVICE,
        "account",
        KEYCHAIN_ACCOUNT,
    ]);
    let (read_status, read_stdout, _) =
        run_keychain_cmd_bounded(read_cmd, None, "secret-tool lookup")?;
    if read_status.success() {
        let s = String::from_utf8_lossy(&read_stdout);
        if !s.trim().is_empty() {
            return decode_key_b64(&s).map(Some).context(
                "Existing Linux secret-tool master key is invalid; refusing to overwrite",
            );
        }
    }
    if !create_if_missing {
        return Ok(None);
    }
    let mut key = [0u8; 32];
    rand::rng().fill_bytes(&mut key);
    let b64 = B64.encode(key);
    let mut store_cmd = Command::new("secret-tool");
    store_cmd.args([
        "store",
        "--label=Codex Native Master Key",
        "service",
        KEYCHAIN_SERVICE,
        "account",
        KEYCHAIN_ACCOUNT,
    ]);
    let (status, _, _) =
        run_keychain_cmd_bounded(store_cmd, Some(b64.as_bytes()), "secret-tool store")?;
    if !status.success() {
        bail!("secret-tool failed to store master key");
    }
    Ok(Some(key))
}

#[cfg(target_os = "windows")]
fn platform_read_or_store_key(create_if_missing: bool) -> Result<Option<[u8; 32]>> {
    let data_dir = cnx_protocol::paths::default_managed_data_dir()
        .context("Cannot resolve managed data directory for DPAPI master key")?;
    let key_file = data_dir.join(".dpapi_master_key");
    if key_file.is_file() {
        let protected = std::fs::read_to_string(&key_file).unwrap_or_default();
        let script = r#"Add-Type -AssemblyName System.Security; $b=[Convert]::FromBase64String($env:CN_DPAPI); $u=[System.Security.Cryptography.ProtectedData]::Unprotect($b,$null,'CurrentUser'); [Convert]::ToBase64String($u)"#;
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-Command", script])
            .env("CN_DPAPI", protected.trim());
        let (status, stdout, _) =
            run_keychain_cmd_bounded(cmd, None, "powershell DPAPI unprotect")?;
        if !status.success() {
            bail!(
                "Existing Windows DPAPI master key could not be unprotected; refusing to overwrite"
            );
        }
        let s = String::from_utf8_lossy(&stdout);
        return decode_key_b64(&s)
            .map(Some)
            .context("Existing Windows DPAPI master key is invalid; refusing to overwrite");
    }
    if !create_if_missing {
        return Ok(None);
    }
    let mut key = [0u8; 32];
    rand::rng().fill_bytes(&mut key);
    let b64 = B64.encode(key);
    let script = r#"Add-Type -AssemblyName System.Security; $b=[Convert]::FromBase64String($env:CN_RAW); $p=[System.Security.Cryptography.ProtectedData]::Protect($b,$null,'CurrentUser'); [Convert]::ToBase64String($p)"#;
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-Command", script])
        .env("CN_RAW", &b64);
    let (status, stdout, _) = run_keychain_cmd_bounded(cmd, None, "powershell DPAPI protect")?;
    if !status.success() {
        bail!("Windows DPAPI failed to protect master key");
    }
    if let Some(parent) = key_file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&key_file, String::from_utf8_lossy(&stdout).trim())?;
    Ok(Some(key))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_read_or_store_key(_create_if_missing: bool) -> Result<Option<[u8; 32]>> {
    Ok(None)
}

/// Fetches or provisions the OS keychain 256-bit master key.
/// Returns `None` in headless tests or when `CODEX_NATIVE_DISABLE_KEYCHAIN` is set.
pub fn get_or_create_master_key() -> Option<[u8; 32]> {
    if cfg!(test) || std::env::var_os("CODEX_NATIVE_DISABLE_KEYCHAIN").is_some() {
        return None;
    }
    if let Ok(guard) = CACHED_MASTER_KEY.lock() {
        if let Some(k) = *guard {
            return Some(k);
        }
    }
    let loaded = platform_read_or_store_key(true).ok().flatten();
    if let Some(k) = loaded {
        if let Ok(mut guard) = CACHED_MASTER_KEY.lock() {
            *guard = Some(k);
        }
    }
    loaded
}

/// Reads an existing OS keychain master key without creating or overwriting it.
pub fn read_existing_master_key() -> Result<Option<[u8; 32]>> {
    if cfg!(test) || std::env::var_os("CODEX_NATIVE_DISABLE_KEYCHAIN").is_some() {
        return Ok(None);
    }
    if let Ok(guard) = CACHED_MASTER_KEY.lock() {
        if let Some(k) = *guard {
            return Ok(Some(k));
        }
    }
    let loaded = platform_read_or_store_key(false)?;
    if let Some(k) = loaded {
        if let Ok(mut guard) = CACHED_MASTER_KEY.lock() {
            *guard = Some(k);
        }
    }
    Ok(loaded)
}

pub fn probe_existing_master_key() -> Option<[u8; 32]> {
    read_existing_master_key().ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_and_open_roundtrip_and_v1_passthrough() {
        let key = [0x42u8; 32];
        let wrong_key = [0x11u8; 32];
        let plaintext = br#"{"version":1,"api_key":{"api_key":"sk-secret"}}"#;

        let sealed = seal_json_payload(plaintext, &key).unwrap();
        assert!(is_sealed_v2_bytes(&sealed));

        let opened = open_json_payload(&sealed, &key).unwrap().unwrap();
        assert_eq!(opened, plaintext);

        assert!(open_json_payload(&sealed, &wrong_key).is_err());

        // Plaintext v1 returns Ok(None) so legacy stores load seamlessly.
        assert!(!is_sealed_v2_bytes(plaintext));
        assert_eq!(open_json_payload(plaintext, &key).unwrap(), None);
    }
}
