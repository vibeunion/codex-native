use super::{BrowserBinary, BrowserPlatform};
use std::path::PathBuf;

pub struct WindowsBrowserPlatform;

impl BrowserPlatform for WindowsBrowserPlatform {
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

        let roots: Vec<PathBuf> = [
            std::env::var_os("PROGRAMFILES"),
            std::env::var_os("PROGRAMFILES(X86)"),
            std::env::var_os("LOCALAPPDATA"),
        ]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .collect();

        let relative_paths: &[(&str, &str)] = &[
            ("Google Chrome", r"Google\Chrome\Application\chrome.exe"),
            ("Microsoft Edge", r"Microsoft\Edge\Application\msedge.exe"),
            (
                "Brave Browser",
                r"BraveSoftware\Brave-Browser\Application\brave.exe",
            ),
            ("Chromium", r"Chromium\Application\chrome.exe"),
        ];

        for root in roots {
            for (name, rel) in relative_paths {
                let candidate = root.join(rel);
                if candidate.is_file() && !found.iter().any(|b| b.executable_path == candidate) {
                    found.push(BrowserBinary {
                        name: (*name).into(),
                        executable_path: candidate,
                    });
                }
            }
        }

        found
    }

    fn default_profile_dir(&self) -> PathBuf {
        let identity = cnx_protocol::AppIdentity::from_environment();
        let app_folder = if identity.brand_name.is_ascii() && !identity.brand_name.trim().is_empty()
        {
            identity.brand_name
        } else {
            identity.slug()
        };
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(app_folder)
            .join("browser-profile")
    }
}
