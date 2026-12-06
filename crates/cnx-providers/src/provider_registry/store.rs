use anyhow::{Context, Result};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use super::{random_suffix, ProviderRegistry};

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
        let parent = self
            .path
            .parent()
            .context("provider registry has no parent directory")?;
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        let payload = serde_json::to_vec_pretty(registry)?;
        let temp = parent.join(format!(".providers-{}.tmp", random_suffix()));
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
}
