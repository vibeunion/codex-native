use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
};

use super::{extract_jwt_exp, extract_jwt_profile, random_urlsafe, AuthProvider, OAuthToken};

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

static STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Debug, Clone)]
pub struct CredentialStore {
    path: PathBuf,
}

impl CredentialStore {
    pub fn default_path() -> PathBuf {
        resolve_default_credentials_path(
            std::env::var_os("CODEX_NATIVE_CREDENTIALS_FILE")
                .or_else(|| std::env::var_os("APP_CREDENTIALS_FILE"))
                .map(PathBuf::from),
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from),
        )
    }

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn load_file(&self) -> Result<CredentialFile> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                if crate::keychain::is_sealed_v2_bytes(&bytes) {
                    let key = crate::keychain::read_existing_master_key()?
                        .context("Encrypted credential store requires access to the existing OS keychain master key")?;
                    let decrypted = crate::keychain::open_json_payload(&bytes, &key)?
                        .context("Missing v2 encrypted credential payload")?;
                    Ok(serde_json::from_slice::<CredentialFile>(&decrypted)?)
                } else {
                    Ok(serde_json::from_slice::<CredentialFile>(&bytes)?)
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(CredentialFile::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn protection_status(&self) -> crate::keychain::CredentialProtectionLevel {
        if let Ok(bytes) = fs::read(&self.path) {
            if crate::keychain::is_sealed_v2_bytes(&bytes) {
                return crate::keychain::CredentialProtectionLevel::OsKeychainAes256Gcm;
            }
            return crate::keychain::CredentialProtectionLevel::LocalFile0600;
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
        if file.records.is_empty()
            && file.api_key.is_none()
            && file.account_tokens.is_empty()
            && file.channel_keys.is_empty()
            && file.named_secrets.is_empty()
        {
            match fs::remove_file(&self.path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            return Ok(());
        }
        let parent = self
            .path
            .parent()
            .context("credential store has no parent directory")?;
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        let raw_payload = serde_json::to_vec_pretty(&CredentialFile {
            version: 1,
            records: file.records.clone(),
            api_key: file.api_key.clone(),
            account_tokens: file.account_tokens.clone(),
            channel_keys: file.channel_keys.clone(),
            named_secrets: file.named_secrets.clone(),
        })?;
        let payload = if let Some(key) = crate::keychain::get_or_create_master_key() {
            crate::keychain::seal_json_payload(&raw_payload, &key)
                .context("Failed to encrypt credential store with OS keychain master key")?
        } else {
            raw_payload
        };
        let temp = parent.join(format!(".credentials-{}.tmp", random_urlsafe(12)));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut temp_file = options.open(&temp)?;
        let written = (|| -> Result<()> {
            temp_file.write_all(&payload)?;
            temp_file.sync_all()?;
            drop(temp_file);
            fs::rename(&temp, &self.path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written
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
