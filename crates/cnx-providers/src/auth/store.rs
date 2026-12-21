use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::SystemTime,
};

use super::{extract_jwt_exp, extract_jwt_profile, AuthProvider, OAuthToken};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountCredential {
    pub id: String,
    pub provider: AuthProvider,
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    pub token_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

impl AccountCredential {
    pub fn is_expired(&self, now: u64) -> bool {
        self.expires_at
            .is_some_and(|expires_at| now + 30 >= expires_at)
    }

    pub fn from_oauth_token(id: impl Into<String>, token: OAuthToken) -> Self {
        let id_token = token
            .raw
            .get("id_token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let profile = id_token
            .as_deref()
            .map(extract_jwt_profile)
            .unwrap_or_else(|| extract_jwt_profile(&token.access_token));
        let expires_at = token
            .expires_at
            .or_else(|| extract_jwt_exp(&token.access_token));
        Self {
            id: id.into(),
            provider: token.provider,
            access_token: token.access_token,
            refresh_token: token.refresh_token,
            id_token,
            account_id: profile.account_id,
            token_type: token.token_type,
            expires_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialRecord {
    pub provider: AuthProvider,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_type: String,
    pub expires_at: Option<u64>,
}

impl From<OAuthToken> for CredentialRecord {
    fn from(token: OAuthToken) -> Self {
        Self {
            provider: token.provider,
            access_token: token.access_token,
            refresh_token: token.refresh_token,
            token_type: token.token_type,
            expires_at: token.expires_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredApiKey {
    pub api_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_base: Option<String>,
}

pub fn normalize_api_base_url(raw: &str) -> String {
    let mut trimmed = raw.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    for suffix in ["/chat/completions", "/responses", "/messages", "/models"] {
        if lower.ends_with(suffix) {
            let cut = trimmed.len().saturating_sub(suffix.len());
            let prefix = trimmed[..cut].trim_end_matches('/');
            if prefix
                .find("://")
                .is_some_and(|scheme_idx| prefix.len() > scheme_idx + 3)
            {
                trimmed = prefix;
                break;
            }
        }
    }
    trimmed.to_string()
}

impl StoredApiKey {
    pub fn matches_api_base(&self, api_base: &str) -> bool {
        let Some(saved) = self.api_base.as_deref() else {
            return false;
        };
        let saved = normalize_api_base_url(saved);
        let current = normalize_api_base_url(api_base);
        !saved.is_empty() && saved == current
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct CredentialFile {
    version: u32,
    #[serde(default)]
    records: HashMap<AuthProvider, CredentialRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<StoredApiKey>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    account_tokens: HashMap<String, AccountCredential>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    channel_keys: HashMap<String, StoredApiKey>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    named_secrets: HashMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    exists: bool,
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Clone, Debug)]
struct CachedCredentialFile {
    stamp: FileStamp,
    is_sealed_v2: bool,
    file: CredentialFile,
}

static STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static CREDENTIAL_FILE_CACHE: LazyLock<std::sync::Mutex<HashMap<PathBuf, CachedCredentialFile>>> =
    LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

fn probe_file_stamp(path: &Path) -> std::io::Result<FileStamp> {
    match fs::metadata(path) {
        Ok(meta) => Ok(FileStamp {
            exists: true,
            len: meta.len(),
            modified: meta.modified().ok(),
        }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(FileStamp {
            exists: false,
            len: 0,
            modified: None,
        }),
        Err(err) => Err(err),
    }
}

fn store_cache_entry(path: &Path, entry: CachedCredentialFile) {
    if let Ok(mut guard) = CREDENTIAL_FILE_CACHE.lock() {
        if guard.len() >= 32 && !guard.contains_key(path) {
            guard.clear();
        }
        guard.insert(path.to_path_buf(), entry);
    }
}

fn invalidate_cache_entry(path: &Path) {
    if let Ok(mut guard) = CREDENTIAL_FILE_CACHE.lock() {
        guard.remove(path);
    }
}

#[derive(Debug, Clone)]
pub struct CredentialStore {
    path: PathBuf,
}

impl CredentialStore {
    pub fn default_path() -> PathBuf {
        if let Some(explicit) = std::env::var_os("CODEX_NATIVE_CREDENTIALS_FILE")
            .or_else(|| std::env::var_os("APP_CREDENTIALS_FILE"))
            .map(PathBuf::from)
            .filter(|path| !path.as_os_str().is_empty())
        {
            return explicit;
        }
        if let Some(managed_dir) = cnx_protocol::paths::default_managed_data_dir() {
            return managed_dir.join("credentials.json");
        }
        resolve_default_credentials_path(
            None,
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from),
        )
    }

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn load_file(&self) -> Result<CredentialFile> {
        let stamp = probe_file_stamp(&self.path)?;
        if let Ok(guard) = CREDENTIAL_FILE_CACHE.lock() {
            if let Some(hit) = guard.get(&self.path).filter(|c| c.stamp == stamp) {
                return Ok(hit.file.clone());
            }
        }
        if !stamp.exists {
            let empty = CredentialFile::default();
            store_cache_entry(
                &self.path,
                CachedCredentialFile {
                    stamp,
                    is_sealed_v2: false,
                    file: empty.clone(),
                },
            );
            return Ok(empty);
        }
        match fs::read(&self.path) {
            Ok(bytes) => {
                let is_sealed_v2 = crate::keychain::is_sealed_v2_bytes(&bytes);
                let parsed = if is_sealed_v2 {
                    let key = crate::keychain::read_existing_master_key()?
                        .context("Encrypted credential store requires access to the existing OS keychain master key")?;
                    let decrypted = crate::keychain::open_json_payload(&bytes, &key)?
                        .context("Missing v2 encrypted credential payload")?;
                    serde_json::from_slice::<CredentialFile>(&decrypted)?
                } else {
                    serde_json::from_slice::<CredentialFile>(&bytes)?
                };
                if let Ok(fresh_stamp) = probe_file_stamp(&self.path) {
                    store_cache_entry(
                        &self.path,
                        CachedCredentialFile {
                            stamp: fresh_stamp,
                            is_sealed_v2,
                            file: parsed.clone(),
                        },
                    );
                }
                Ok(parsed)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                invalidate_cache_entry(&self.path);
                Ok(CredentialFile::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn protection_status(&self) -> crate::keychain::CredentialProtectionLevel {
        if let Ok(stamp) = probe_file_stamp(&self.path) {
            if stamp.exists {
                if let Ok(guard) = CREDENTIAL_FILE_CACHE.lock() {
                    if let Some(hit) = guard.get(&self.path).filter(|c| c.stamp == stamp) {
                        return if hit.is_sealed_v2 {
                            crate::keychain::CredentialProtectionLevel::OsKeychainAes256Gcm
                        } else {
                            crate::keychain::CredentialProtectionLevel::LocalFile0600
                        };
                    }
                }
                if let Ok(bytes) = fs::read(&self.path) {
                    if crate::keychain::is_sealed_v2_bytes(&bytes) {
                        return crate::keychain::CredentialProtectionLevel::OsKeychainAes256Gcm;
                    }
                    return crate::keychain::CredentialProtectionLevel::LocalFile0600;
                }
            }
        }
        if crate::keychain::probe_existing_master_key().is_some() {
            crate::keychain::CredentialProtectionLevel::OsKeychainAes256Gcm
        } else {
            crate::keychain::CredentialProtectionLevel::LocalFile0600
        }
    }

    pub fn migrate_to_keychain(&self) -> Result<crate::keychain::CredentialProtectionLevel> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let file = self.load_file()?;
        self.write_file(&file)?;
        Ok(self.protection_status())
    }

    fn write_file(&self, file: &CredentialFile) -> Result<()> {
        invalidate_cache_entry(&self.path);
        if file.records.is_empty()
            && file.api_key.is_none()
            && file.account_tokens.is_empty()
            && file.channel_keys.is_empty()
            && file.named_secrets.is_empty()
        {
            cnx_protocol::paths::remove_file_clearing_readonly(&self.path)?;
            store_cache_entry(
                &self.path,
                CachedCredentialFile {
                    stamp: FileStamp {
                        exists: false,
                        len: 0,
                        modified: None,
                    },
                    is_sealed_v2: false,
                    file: CredentialFile::default(),
                },
            );
            return Ok(());
        }
        let normalized = CredentialFile {
            version: 1,
            records: file.records.clone(),
            api_key: file.api_key.clone(),
            account_tokens: file.account_tokens.clone(),
            channel_keys: file.channel_keys.clone(),
            named_secrets: file.named_secrets.clone(),
        };
        let raw_payload = serde_json::to_vec_pretty(&normalized)?;
        let (payload, is_sealed_v2) = if let Some(key) = crate::keychain::get_or_create_master_key()
        {
            (
                crate::keychain::seal_json_payload(&raw_payload, &key)
                    .context("Failed to encrypt credential store with OS keychain master key")?,
                true,
            )
        } else {
            (raw_payload, false)
        };
        cnx_protocol::paths::write_atomic_file_secure(&self.path, &payload, true)?;
        if let Ok(stamp) = probe_file_stamp(&self.path) {
            store_cache_entry(
                &self.path,
                CachedCredentialFile {
                    stamp,
                    is_sealed_v2,
                    file: normalized,
                },
            );
        }
        Ok(())
    }

    pub fn load(&self) -> Result<HashMap<AuthProvider, CredentialRecord>> {
        Ok(self.load_file()?.records)
    }

    pub fn save(&self, record: CredentialRecord) -> Result<()> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.records.insert(record.provider, record);
        self.write_file(&file)
    }

    pub fn remove(&self, provider: AuthProvider) -> Result<()> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.records.remove(&provider);
        self.write_file(&file)
    }

    pub fn load_api_key(&self) -> Result<Option<StoredApiKey>> {
        Ok(self.load_file()?.api_key)
    }

    pub fn save_api_key(&self, record: StoredApiKey) -> Result<()> {
        if record.api_key.trim().is_empty() {
            bail!("API key must not be empty");
        }
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.api_key = Some(record);
        self.write_file(&file)
    }

    pub fn remove_api_key(&self) -> Result<()> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.api_key = None;
        self.write_file(&file)
    }

    pub fn load_account_tokens(&self) -> Result<HashMap<String, AccountCredential>> {
        Ok(self.load_file()?.account_tokens)
    }

    pub fn get_account_token(&self, id: &str) -> Result<Option<AccountCredential>> {
        Ok(self.load_file()?.account_tokens.remove(id))
    }

    pub fn save_account_token(&self, cred: AccountCredential) -> Result<()> {
        if cred.id.trim().is_empty() || cred.access_token.trim().is_empty() {
            bail!("Account credential id and access token must not be empty");
        }
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.account_tokens.insert(cred.id.clone(), cred);
        self.write_file(&file)
    }

    pub fn remove_account_token(&self, id: &str) -> Result<()> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.account_tokens.remove(id);
        self.write_file(&file)
    }

    pub fn load_channel_keys(&self) -> Result<HashMap<String, StoredApiKey>> {
        Ok(self.load_file()?.channel_keys)
    }

    pub fn get_channel_key(&self, channel_id: &str) -> Result<Option<StoredApiKey>> {
        Ok(self.load_file()?.channel_keys.remove(channel_id))
    }

    pub fn save_channel_key(
        &self,
        channel_id: impl Into<String>,
        record: StoredApiKey,
    ) -> Result<()> {
        let channel_id = channel_id.into();
        if channel_id.trim().is_empty() || record.api_key.trim().is_empty() {
            bail!("Channel id and API key must not be empty");
        }
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.channel_keys.insert(channel_id, record);
        self.write_file(&file)
    }

    pub fn remove_channel_key(&self, channel_id: &str) -> Result<()> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.channel_keys.remove(channel_id);
        self.write_file(&file)
    }

    pub fn get_named_secret(&self, name: &str) -> Result<Option<String>> {
        Ok(self.load_file()?.named_secrets.remove(name.trim()))
    }

    pub fn save_named_secret(&self, name: &str, value: &str) -> Result<()> {
        let key = name.trim();
        anyhow::ensure!(!key.is_empty(), "Secret name must not be empty");
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        if value.trim().is_empty() {
            file.named_secrets.remove(key);
        } else {
            file.named_secrets
                .insert(key.to_string(), value.trim().to_string());
        }
        self.write_file(&file)
    }

    pub fn remove_named_secret(&self, name: &str) -> Result<()> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.load_file()?;
        file.named_secrets.remove(name.trim());
        self.write_file(&file)
    }
}

pub(super) fn resolve_default_credentials_path(
    explicit_file: Option<PathBuf>,
    home_dir: Option<PathBuf>,
) -> PathBuf {
    if let Some(file) = explicit_file.filter(|path| !path.as_os_str().is_empty()) {
        return file;
    }
    home_dir
        .filter(|path| !path.as_os_str().is_empty())
        .map(|home| home.join(".local/share/codex-native/credentials.json"))
        .unwrap_or_else(|| PathBuf::from("credentials.json"))
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn credential_store_memory_cache_stays_coherent_across_fast_writes_and_external_edits() {
        let dir = tempfile::tempdir().unwrap();
        let cred_path = dir.path().join("credentials.json");
        let store = CredentialStore::new(&cred_path);

        assert_eq!(store.load_api_key().unwrap(), None);

        // Rapid back-to-back writes within the same filesystem timestamp tick must immediately
        // reflect the latest value in memory.
        store
            .save_api_key(StoredApiKey {
                api_key: "sk-first".into(),
                api_base: None,
            })
            .unwrap();
        assert_eq!(store.load_api_key().unwrap().unwrap().api_key, "sk-first");

        store
            .save_api_key(StoredApiKey {
                api_key: "sk-second-longer".into(),
                api_base: Some("https://api.openai.com/v1".into()),
            })
            .unwrap();
        assert_eq!(
            store.load_api_key().unwrap().unwrap().api_key,
            "sk-second-longer"
        );

        // Out-of-band external file change (different byte length) invalidates the stamp cache.
        fs::write(
            &cred_path,
            r#"{"version":1,"api_key":{"api_key":"sk-external-edit-value"}}"#,
        )
        .unwrap();
        assert_eq!(
            store.load_api_key().unwrap().unwrap().api_key,
            "sk-external-edit-value"
        );

        store.remove_api_key().unwrap();
        assert_eq!(store.load_api_key().unwrap(), None);

        // Read-only target file must self-heal on save and remove.
        store
            .save_channel_key(
                "ch_glm",
                StoredApiKey {
                    api_key: "sk-readonly-before".into(),
                    api_base: None,
                },
            )
            .unwrap();
        let mut perms = fs::metadata(&cred_path).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&cred_path, perms).unwrap();

        store
            .save_channel_key(
                "ch_glm",
                StoredApiKey {
                    api_key: "sk-readonly-after".into(),
                    api_base: None,
                },
            )
            .unwrap();
        assert_eq!(
            store.get_channel_key("ch_glm").unwrap().unwrap().api_key,
            "sk-readonly-after"
        );
    }
}
