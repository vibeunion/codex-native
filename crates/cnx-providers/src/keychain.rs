//! OS-native Keychain-backed master key & AES-256-GCM credential envelope.
//!
//! Uses system keychain facilities cleanly without introducing third-party C/Rust keychain crates:
//! - macOS: `/usr/bin/security`
//! - Linux: `secret-tool` (libsecret)
//! - Windows: direct Win32 `CryptProtectData` / `CryptUnprotectData` (`crypt32.dll`) DPAPI file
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
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::{Command, Stdio};

#[cfg(any(target_os = "macos", target_os = "linux"))]
const KEYCHAIN_SERVICE: &str = "codex-native.master-key";
#[cfg(any(target_os = "macos", target_os = "linux"))]
const KEYCHAIN_ACCOUNT: &str = "default";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MasterKeyCacheState {
    Unprobed,
    Missing,
    Present([u8; 32]),
}

static CACHED_MASTER_KEY: std::sync::Mutex<MasterKeyCacheState> =
    std::sync::Mutex::new(MasterKeyCacheState::Unprobed);

fn read_with_negative_cache<F>(
    cache: &std::sync::Mutex<MasterKeyCacheState>,
    probe: F,
) -> Result<Option<[u8; 32]>>
where
    F: FnOnce() -> Result<Option<[u8; 32]>>,
{
    if let Ok(guard) = cache.lock() {
        match *guard {
            MasterKeyCacheState::Present(k) => return Ok(Some(k)),
            MasterKeyCacheState::Missing => return Ok(None),
            MasterKeyCacheState::Unprobed => {}
        }
    }
    let loaded = probe()?;
    if let Ok(mut guard) = cache.lock() {
        *guard = match loaded {
            Some(k) => MasterKeyCacheState::Present(k),
            None => MasterKeyCacheState::Missing,
        };
    }
    Ok(loaded)
}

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

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn decode_key_b64(raw: &str) -> Option<[u8; 32]> {
    let bytes = B64.decode(raw.trim()).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Some(key)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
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
mod win_dpapi {
    use anyhow::{bail, Result};

    #[repr(C)]
    struct CryptoApiBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const CryptoApiBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const CryptoApiBlob,
            pv_reserved: *mut core::ffi::c_void,
            p_prompt_struct: *mut core::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut CryptoApiBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const CryptoApiBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const CryptoApiBlob,
            pv_reserved: *mut core::ffi::c_void,
            p_prompt_struct: *mut core::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut CryptoApiBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }

    pub(super) fn protect_current_user(plaintext: &[u8]) -> Result<Vec<u8>> {
        let in_blob = CryptoApiBlob {
            cb_data: plaintext.len() as u32,
            pb_data: plaintext.as_ptr() as *mut u8,
        };
        let mut out_blob = CryptoApiBlob {
            cb_data: 0,
            pb_data: core::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                core::ptr::null(),
                core::ptr::null(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            bail!(
                "CryptProtectData failed: {}",
                std::io::Error::last_os_error()
            );
        }
        let bytes =
            unsafe { core::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) }
                .to_vec();
        unsafe {
            LocalFree(out_blob.pb_data.cast());
        }
        Ok(bytes)
    }

    pub(super) fn unprotect_current_user(ciphertext: &[u8]) -> Result<Vec<u8>> {
        if ciphertext.is_empty() {
            bail!("Empty DPAPI ciphertext");
        }
        let in_blob = CryptoApiBlob {
            cb_data: ciphertext.len() as u32,
            pb_data: ciphertext.as_ptr() as *mut u8,
        };
        let mut out_blob = CryptoApiBlob {
            cb_data: 0,
            pb_data: core::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                core::ptr::null_mut(),
                core::ptr::null(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            bail!(
                "CryptUnprotectData failed: {}",
                std::io::Error::last_os_error()
            );
        }
        let bytes =
            unsafe { core::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) }
                .to_vec();
        unsafe {
            LocalFree(out_blob.pb_data.cast());
        }
        Ok(bytes)
    }
}

#[cfg(target_os = "windows")]
fn platform_read_or_store_key(create_if_missing: bool) -> Result<Option<[u8; 32]>> {
    let data_dir = cnx_protocol::paths::default_managed_data_dir()
        .context("Cannot resolve managed data directory for DPAPI master key")?;
    let key_file = data_dir.join(".dpapi_master_key");
    if key_file.is_file() {
        let protected = std::fs::read_to_string(&key_file).unwrap_or_default();
        let encrypted = B64
            .decode(protected.trim())
            .context("Existing Windows DPAPI master key is not valid Base64")?;
        let raw = win_dpapi::unprotect_current_user(&encrypted).context(
            "Existing Windows DPAPI master key could not be unprotected; refusing to overwrite",
        )?;
        if raw.len() != 32 {
            bail!("Existing Windows DPAPI master key has invalid length; refusing to overwrite");
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&raw);
        return Ok(Some(key));
    }
    if !create_if_missing {
        return Ok(None);
    }
    let mut key = [0u8; 32];
    rand::rng().fill_bytes(&mut key);
    let encrypted = win_dpapi::protect_current_user(&key)
        .context("Windows DPAPI failed to protect master key")?;
    if let Some(parent) = key_file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&key_file, B64.encode(encrypted))?;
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
        if let MasterKeyCacheState::Present(k) = *guard {
            return Some(k);
        }
    }
    let loaded = platform_read_or_store_key(true).ok().flatten();
    if let Ok(mut guard) = CACHED_MASTER_KEY.lock() {
        *guard = match loaded {
            Some(k) => MasterKeyCacheState::Present(k),
            None => MasterKeyCacheState::Missing,
        };
    }
    loaded
}

/// Reads an existing OS keychain master key without creating or overwriting it.
pub fn read_existing_master_key() -> Result<Option<[u8; 32]>> {
    if cfg!(test) || std::env::var_os("CODEX_NATIVE_DISABLE_KEYCHAIN").is_some() {
        return Ok(None);
    }
    read_with_negative_cache(&CACHED_MASTER_KEY, || platform_read_or_store_key(false))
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

    #[test]
    fn negative_keychain_probe_is_cached_without_repeating_subprocess_calls() {
        let cache = std::sync::Mutex::new(MasterKeyCacheState::Unprobed);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        for _ in 0..5 {
            let res = read_with_negative_cache(&cache, || {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(None)
            })
            .unwrap();
            assert_eq!(res, None);
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
