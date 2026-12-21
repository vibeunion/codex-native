use anyhow::{Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

use super::ProviderRegistry;

pub struct ProviderRegistryStore {
    path: PathBuf,
}

impl ProviderRegistryStore {
    pub fn for_root(root: impl AsRef<Path>) -> Self {
        Self {
            path: root.as_ref().join("providers.json"),
        }
    }

    pub fn for_path(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<ProviderRegistry> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(serde_json::from_slice::<ProviderRegistry>(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(ProviderRegistry::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, registry: &ProviderRegistry) -> Result<()> {
        let _parent = self
            .path
            .parent()
            .context("provider registry has no parent directory")?;
        let payload = serde_json::to_vec_pretty(registry)?;
        cnx_protocol::paths::write_atomic_file_secure(&self.path, &payload, true)
            .with_context(|| format!("failed saving provider registry {}", self.path.display()))
    }
}
