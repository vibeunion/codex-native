use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::process::Command;
use std::time::Duration;

/// Built-in GitHub proxy mirror prefixes used as automatic fallbacks when
/// direct access to `github.com` / `raw.githubusercontent.com` is blocked or times out.
pub const DEFAULT_GH_PROXY_MIRRORS: &[&str] = &[
    "https://gh-proxy.com/",
    "https://ghfast.top/",
    "https://ghproxy.net/",
];

pub fn is_github_web_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://github.com/")
        || trimmed.starts_with("http://github.com/")
        || trimmed.starts_with("https://raw.githubusercontent.com/")
}

fn prefix_github_url(prefix: &str, raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    let p = prefix.trim();
    if p.is_empty() || !is_github_web_url(trimmed) || trimmed.starts_with(p) {
        return trimmed.to_string();
    }
    if p.ends_with('/') {
        format!("{p}{trimmed}")
    } else {
        format!("{p}/{trimmed}")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyConfig {
    pub http_proxy: String,
    pub https_proxy: String,
    pub all_proxy: String,
    pub no_proxy: String,
    /// Optional GitHub REST API base URL override (e.g. `https://gh-api.example.com`).
    pub github_api_proxy: String,
    /// Optional GitHub clone/download accelerator prefix (e.g. `https://gh-proxy.com/`).
    pub gh_clone_proxy: String,
}

impl ProxyConfig {
    pub fn is_empty(&self) -> bool {
        self.http_proxy.trim().is_empty()
            && self.https_proxy.trim().is_empty()
            && self.all_proxy.trim().is_empty()
            && self.no_proxy.trim().is_empty()
            && self.github_api_proxy.trim().is_empty()
            && self.gh_clone_proxy.trim().is_empty()
    }

    pub fn github_api_base(&self) -> String {
        let custom = self.github_api_proxy.trim().trim_end_matches('/');
        if custom.is_empty() {
            "https://api.github.com".to_string()
        } else {
            custom.to_string()
        }
    }

    pub fn rewrite_github_url(&self, raw_url: &str) -> String {
        prefix_github_url(&self.gh_clone_proxy, raw_url)
    }

    /// Return ordered unique candidate URLs for fetching a GitHub resource:
    /// user-configured `gh_clone_proxy` (if set) -> direct URL -> built-in `gh-proxy` mirrors.
    /// Non-GitHub URLs are returned as a single unchanged entry.
    pub fn github_url_candidates(&self, raw_url: &str) -> Vec<String> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        if !is_github_web_url(trimmed) {
            return vec![trimmed.to_string()];
        }
        let mut out = Vec::with_capacity(2 + DEFAULT_GH_PROXY_MIRRORS.len());
        let mut push_unique = |candidate: String| {
            if !candidate.is_empty() && !out.iter().any(|existing| existing == &candidate) {
                out.push(candidate);
            }
        };

        if !self.gh_clone_proxy.trim().is_empty() {
            push_unique(prefix_github_url(&self.gh_clone_proxy, trimmed));
        }
        push_unique(trimmed.to_string());
        for mirror in DEFAULT_GH_PROXY_MIRRORS {
            push_unique(prefix_github_url(mirror, trimmed));
        }
        out
    }

    pub fn apply_to_command(&self, cmd: &mut Command) {
        if !self.http_proxy.trim().is_empty() {
            let v = self.http_proxy.trim();
            cmd.env("HTTP_PROXY", v).env("http_proxy", v);
        }
        if !self.https_proxy.trim().is_empty() {
            let v = self.https_proxy.trim();
            cmd.env("HTTPS_PROXY", v).env("https_proxy", v);
        }
        if !self.all_proxy.trim().is_empty() {
            let v = self.all_proxy.trim();
            cmd.env("ALL_PROXY", v).env("all_proxy", v);
        }
        if !self.no_proxy.trim().is_empty() {
            let v = self.no_proxy.trim();
            cmd.env("NO_PROXY", v).env("no_proxy", v);
        }
        if !self.github_api_proxy.trim().is_empty() {
            if let Ok(parsed) = reqwest::Url::parse(self.github_api_proxy.trim()) {
                if let Some(host) = parsed.host_str() {
                    cmd.env("GH_HOST", host);
                }
            }
        }
    }

    pub fn build_reqwest_client(&self, timeout_secs: u64) -> Result<reqwest::Client> {
        self.build_reqwest_client_with_connect_timeout(timeout_secs, 10)
    }

    pub fn build_reqwest_client_with_connect_timeout(
        &self,
        timeout_secs: u64,
        connect_timeout_secs: u64,
    ) -> Result<reqwest::Client> {
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs.max(5)))
            .connect_timeout(Duration::from_secs(connect_timeout_secs.max(3)))
            .user_agent("codex-native/0.2");

        let no_proxy = (!self.no_proxy.trim().is_empty())
            .then(|| reqwest::NoProxy::from_string(self.no_proxy.trim()))
            .flatten();

        let attach_proxy = |mut p: reqwest::Proxy| -> reqwest::Proxy {
            if let Some(np) = no_proxy.clone() {
                p = p.no_proxy(Some(np));
            }
            p
        };

        let is_http_scheme = |u: &str| u.starts_with("http://") || u.starts_with("https://");

        if !self.http_proxy.trim().is_empty() && is_http_scheme(self.http_proxy.trim()) {
            let p = reqwest::Proxy::http(self.http_proxy.trim())
                .context("Invalid HTTP proxy URL")?;
            builder = builder.proxy(attach_proxy(p));
        }
        if !self.https_proxy.trim().is_empty() && is_http_scheme(self.https_proxy.trim()) {
            let p = reqwest::Proxy::https(self.https_proxy.trim())
                .context("Invalid HTTPS proxy URL")?;
            builder = builder.proxy(attach_proxy(p));
        }
        if self.http_proxy.trim().is_empty()
            && self.https_proxy.trim().is_empty()
            && !self.all_proxy.trim().is_empty()
            && is_http_scheme(self.all_proxy.trim())
        {
            let p = reqwest::Proxy::all(self.all_proxy.trim())
                .context("Invalid ALL proxy URL")?;
            builder = builder.proxy(attach_proxy(p));
        }

        builder.build().context("Failed to build HTTP client")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_github_urls_and_normalizes_api_base() {
        let mut cfg = ProxyConfig::default();
        assert_eq!(cfg.github_api_base(), "https://api.github.com");
        assert_eq!(
            cfg.rewrite_github_url("https://github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );

        cfg.gh_clone_proxy = "https://gh-proxy.com/".into();
        cfg.github_api_proxy = "https://gh-api.example.com/".into();
        assert_eq!(cfg.github_api_base(), "https://gh-api.example.com");
        assert_eq!(
            cfg.rewrite_github_url("https://github.com/org/repo.git"),
            "https://gh-proxy.com/https://github.com/org/repo.git"
        );
        assert_eq!(
            cfg.rewrite_github_url("https://gitlab.com/org/repo.git"),
            "https://gitlab.com/org/repo.git"
        );
    }

    #[test]
    fn builds_reqwest_client_with_http_and_socks_proxies() {
        let cfg = ProxyConfig {
            http_proxy: "http://127.0.0.1:7890".into(),
            https_proxy: "http://127.0.0.1:7890".into(),
            all_proxy: "socks5://127.0.0.1:1080".into(),
            no_proxy: "localhost,127.0.0.1".into(),
            ..Default::default()
        };
        assert!(cfg.build_reqwest_client(15).is_ok());

        let mut cmd = Command::new("echo");
        cfg.apply_to_command(&mut cmd);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.iter().any(|(k, v)| *k == "HTTPS_PROXY" && *v == Some("http://127.0.0.1:7890".as_ref())));
        assert!(envs.iter().any(|(k, v)| *k == "ALL_PROXY" && *v == Some("socks5://127.0.0.1:1080".as_ref())));
    }

    #[test]
    fn builds_ordered_github_candidates_with_gh_proxy_fallbacks() {
        let empty = ProxyConfig::default();
        let default_candidates =
            empty.github_url_candidates("https://raw.githubusercontent.com/a/b/main/marketplace.json");
        assert_eq!(
            default_candidates,
            vec![
                "https://raw.githubusercontent.com/a/b/main/marketplace.json",
                "https://gh-proxy.com/https://raw.githubusercontent.com/a/b/main/marketplace.json",
                "https://ghfast.top/https://raw.githubusercontent.com/a/b/main/marketplace.json",
                "https://ghproxy.net/https://raw.githubusercontent.com/a/b/main/marketplace.json",
            ]
        );

        let custom = ProxyConfig {
            gh_clone_proxy: "https://gh-proxy.com".into(),
            ..Default::default()
        };
        let custom_candidates = custom.github_url_candidates("https://github.com/org/repo.git");
        assert_eq!(
            custom_candidates[0],
            "https://gh-proxy.com/https://github.com/org/repo.git"
        );
        assert_eq!(custom_candidates[1], "https://github.com/org/repo.git");
        assert!(custom_candidates.contains(&"https://ghfast.top/https://github.com/org/repo.git".into()));

        assert_eq!(
            custom.github_url_candidates("git@github.com:org/repo.git"),
            vec!["git@github.com:org/repo.git"]
        );
    }
}
