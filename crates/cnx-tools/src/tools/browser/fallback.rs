use super::{BrowserBinary, BrowserPlatform};
use std::path::PathBuf;

pub struct FallbackBrowserPlatform;

impl BrowserPlatform for FallbackBrowserPlatform {
    fn discover_binaries(&self) -> Vec<BrowserBinary> {
        let mut found = Vec::new();
        if let Ok(custom) = std::env::var("CODEX_BROWSER_PATH") {
            let path = PathBuf::from(custom.trim());
            if path.is_file() {
                found.push(BrowserBinary {
                    name: "Custom Browser".into(),
                    executable_path: path,
                });
            }
        }

        let path_var = std::env::var_os("PATH").unwrap_or_default();
        let names = [
            ("Google Chrome", "google-chrome"),
            ("Chromium", "chromium"),
            ("Chromium Browser", "chromium-browser"),
            ("Microsoft Edge", "microsoft-edge"),
            ("Brave Browser", "brave-browser"),
        ];
        for dir in std::env::split_paths(&path_var) {
            for (label, bin) in names {
                let candidate = dir.join(bin);
                if candidate.is_file() && !found.iter().any(|b| b.executable_path == candidate) {
                    found.push(BrowserBinary {
                        name: label.into(),
                        executable_path: candidate,
                    });
                }
            }
        }
        found
    }

    fn default_profile_dir(&self) -> PathBuf {
        let slug = cnx_protocol::AppIdentity::compiled_slug();
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(std::env::temp_dir)
            .join(slug)
            .join("browser-profile")
    }
}
