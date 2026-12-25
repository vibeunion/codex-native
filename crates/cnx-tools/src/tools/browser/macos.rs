use super::{BrowserBinary, BrowserPlatform};
use std::path::PathBuf;

pub struct MacOsBrowserPlatform;

impl BrowserPlatform for MacOsBrowserPlatform {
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

        let home = std::env::var_os("HOME").map(PathBuf::from);
        let candidates: &[(&str, &str)] = &[
            (
                "Google Chrome",
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            ),
            (
                "Google Chrome Canary",
                "/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary",
            ),
            (
                "Microsoft Edge",
                "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            ),
            (
                "Chromium",
                "/Applications/Chromium.app/Contents/MacOS/Chromium",
            ),
            (
                "Brave Browser",
                "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            ),
            ("Arc", "/Applications/Arc.app/Contents/MacOS/Arc"),
        ];

        for (name, raw_path) in candidates {
            let path = PathBuf::from(raw_path);
            if path.is_file() {
                found.push(BrowserBinary {
                    name: (*name).into(),
                    executable_path: path,
                });
            }
            if let Some(home_dir) = &home {
                let rel = raw_path.trim_start_matches('/');
                let user_path = home_dir.join(rel);
                if user_path.is_file()
                    && !found.iter().any(|item| item.executable_path == user_path)
                {
                    found.push(BrowserBinary {
                        name: format!("{name} (User)"),
                        executable_path: user_path,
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
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Library/Application Support")
            .join(app_folder)
            .join("browser-profile")
    }
}
