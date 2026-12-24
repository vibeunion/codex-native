use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::Command;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

/// Built-in GitHub proxy mirror prefixes used as automatic fallbacks when
/// direct access to `github.com` / `raw.githubusercontent.com` is blocked or times out.
pub const DEFAULT_GH_PROXY_MIRRORS: &[&str] = &[
    "https://gh-proxy.com/",
    "https://ghfast.top/",
    "https://ghproxy.net/",
    "https://gh.llkk.cc/",
];

const DEFAULT_HTTP_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Built-in Hugging Face mirror bases used when `huggingface.co` is unreachable.
pub const DEFAULT_HF_MIRRORS: &[&str] = &["https://hf-mirror.com"];

const MIRROR_HEALTH_TTL: Duration = Duration::from_secs(600);
const MIRROR_PROBE_TARGET_URL: &str =
    "https://raw.githubusercontent.com/vibeunion/codex-native/main/Cargo.toml";

#[derive(Default)]
struct MirrorHealthState {
    direct_unreachable_until: Option<Instant>,
    preferred_mirror: Option<(String, Instant)>,
}

static MIRROR_HEALTH: OnceLock<RwLock<MirrorHealthState>> = OnceLock::new();

fn mirror_health_lock() -> &'static RwLock<MirrorHealthState> {
    MIRROR_HEALTH.get_or_init(|| RwLock::new(MirrorHealthState::default()))
}

fn normalize_mirror_prefix(prefix: &str) -> String {
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        String::new()
    } else if trimmed.ends_with('/') {
        trimmed.to_string()
    } else {
        format!("{trimmed}/")
    }
}

pub fn is_github_web_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://github.com/")
        || trimmed.starts_with("http://github.com/")
        || trimmed.starts_with("https://raw.githubusercontent.com/")
}

pub fn is_huggingface_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://huggingface.co/") || trimmed.starts_with("http://huggingface.co/")
}

pub fn looks_like_html_error_page(body: &str) -> bool {
    let head = body.trim_start();
    let prefix: String = head.chars().take(64).collect();
    let lower = prefix.to_ascii_lowercase();
    lower.starts_with("<!doctype html") || lower.starts_with("<html")
}

/// Extract the `gh-proxy` mirror prefix when `candidate_url` wraps `raw_url`.
pub fn extract_mirror_prefix(candidate_url: &str, raw_url: &str) -> Option<String> {
    let cand = candidate_url.trim();
    let raw = raw_url.trim();
    if cand == raw || !cand.ends_with(raw) || cand.len() <= raw.len() {
        return None;
    }
    let prefix = &cand[..cand.len() - raw.len()];
    let norm = normalize_mirror_prefix(prefix);
    (!norm.is_empty()).then_some(norm)
}

pub fn record_github_direct_unreachable() {
    if let Ok(mut guard) = mirror_health_lock().write() {
        guard.direct_unreachable_until = Some(Instant::now() + MIRROR_HEALTH_TTL);
    }
}

pub fn record_github_direct_reachable() {
    if let Ok(mut guard) = mirror_health_lock().write() {
        guard.direct_unreachable_until = None;
    }
}

pub fn record_github_mirror_success(mirror_prefix: &str) {
    let norm = normalize_mirror_prefix(mirror_prefix);
    if norm.is_empty() {
        return;
    }
    if let Ok(mut guard) = mirror_health_lock().write() {
        guard.preferred_mirror = Some((norm, Instant::now() + MIRROR_HEALTH_TTL));
    }
}

pub fn record_candidate_outcome(raw_url: &str, candidate_url: &str, ok: bool) {
    let raw = raw_url.trim();
    let cand = candidate_url.trim();
    if !is_github_web_url(raw) {
        return;
    }
    if cand == raw {
        if ok {
            record_github_direct_reachable();
        } else {
            record_github_direct_unreachable();
        }
    } else if ok {
        if let Some(prefix) = extract_mirror_prefix(cand, raw) {
            record_github_mirror_success(&prefix);
        }
    }
}

pub fn is_github_direct_marked_unreachable() -> bool {
    let now = Instant::now();
    mirror_health_lock()
        .read()
        .ok()
        .and_then(|g| g.direct_unreachable_until)
        .is_some_and(|until| until > now)
}

pub fn preferred_github_mirror() -> Option<String> {
    let now = Instant::now();
    mirror_health_lock().read().ok().and_then(|g| {
        g.preferred_mirror
            .as_ref()
            .and_then(|(prefix, until)| (*until > now).then(|| prefix.clone()))
    })
}

pub fn clear_mirror_health_cache() {
    if let Ok(mut guard) = mirror_health_lock().write() {
        *guard = MirrorHealthState::default();
    }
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
    /// Opt-in flag to allow built-in third-party `DEFAULT_GH_PROXY_MIRRORS` fallbacks.
    #[serde(default)]
    pub enable_builtin_gh_mirrors: bool,
}

impl ProxyConfig {
    pub fn is_empty(&self) -> bool {
        self.http_proxy.trim().is_empty()
            && self.https_proxy.trim().is_empty()
            && self.all_proxy.trim().is_empty()
            && self.no_proxy.trim().is_empty()
            && self.github_api_proxy.trim().is_empty()
            && self.gh_clone_proxy.trim().is_empty()
            && !self.enable_builtin_gh_mirrors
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
    /// user-configured `gh_clone_proxy` (if set) -> direct URL -> opt-in built-in `gh-proxy` mirrors.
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
        if self.enable_builtin_gh_mirrors {
            for mirror in DEFAULT_GH_PROXY_MIRRORS {
                push_unique(prefix_github_url(mirror, trimmed));
            }
        }
        out
    }

    /// Health-aware version of `github_url_candidates`:
    /// prioritizes the last working mirror and demotes direct `github.com` when direct access
    /// recently failed, while keeping `github_url_candidates` pure and deterministic.
    pub fn github_url_candidates_prioritized(&self, raw_url: &str) -> Vec<String> {
        let mut out = self.github_url_candidates(raw_url);
        let trimmed = raw_url.trim();
        if out.len() <= 1 || !is_github_web_url(trimmed) {
            return out;
        }

        if self.gh_clone_proxy.trim().is_empty() && self.enable_builtin_gh_mirrors {
            let direct_unreachable = is_github_direct_marked_unreachable();
            if direct_unreachable {
                if let Some(pos) = out.iter().position(|u| u == trimmed) {
                    let direct = out.remove(pos);
                    out.push(direct);
                }
            }
            if let Some(pref) = preferred_github_mirror() {
                let preferred_url = prefix_github_url(&pref, trimmed);
                if let Some(pos) = out.iter().position(|u| u == &preferred_url) {
                    let target_idx = if direct_unreachable {
                        0
                    } else {
                        1.min(out.len())
                    };
                    if pos != target_idx {
                        let item = out.remove(pos);
                        let insert_at = target_idx.min(out.len());
                        out.insert(insert_at, item);
                    }
                }
            }
        }
        out
    }

    /// Return ordered unique candidate URLs for a Hugging Face asset, adding `hf-mirror.com`
    /// fallback when mirror fallback or `gh_clone_proxy` is configured.
    pub fn huggingface_url_candidates(&self, raw_url: &str) -> Vec<String> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        if !is_huggingface_url(trimmed) {
            return vec![trimmed.to_string()];
        }
        let use_mirrors = self.enable_builtin_gh_mirrors || !self.gh_clone_proxy.trim().is_empty();
        if !use_mirrors {
            return vec![trimmed.to_string()];
        }

        let rel = trimmed
            .strip_prefix("https://huggingface.co/")
            .or_else(|| trimmed.strip_prefix("http://huggingface.co/"))
            .unwrap_or("");
        let mut mirrors = Vec::with_capacity(1 + DEFAULT_HF_MIRRORS.len());
        for base in DEFAULT_HF_MIRRORS {
            let clean_base = base.trim_end_matches('/');
            mirrors.push(format!("{clean_base}/{rel}"));
        }

        let mut out = Vec::with_capacity(1 + mirrors.len());
        if is_github_direct_marked_unreachable() {
            out.extend(mirrors);
            out.push(trimmed.to_string());
        } else {
            out.push(trimmed.to_string());
            out.extend(mirrors);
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
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ClientPoolKey {
    http_proxy: String,
    https_proxy: String,
    all_proxy: String,
    no_proxy: String,
    timeout_secs: u64,
    connect_timeout_secs: u64,
}

static CLIENT_POOL: std::sync::OnceLock<
    std::sync::RwLock<std::collections::HashMap<ClientPoolKey, reqwest::Client>>,
> = std::sync::OnceLock::new();

const MAX_CLIENT_POOL_SIZE: usize = 16;

/// Returns a cached process-wide default HTTP client with connection pooling and HTTP/2 keep-alive.
pub fn default_http_client(
    timeout_secs: u64,
    connect_timeout_secs: u64,
) -> Result<reqwest::Client> {
    ProxyConfig::default()
        .build_reqwest_client_with_connect_timeout(timeout_secs, connect_timeout_secs)
}

fn apply_proxy_settings(
    mut builder: reqwest::ClientBuilder,
    http_proxy: &str,
    https_proxy: &str,
    all_proxy: &str,
    no_proxy_str: &str,
) -> Result<reqwest::ClientBuilder> {
    let no_proxy = (!no_proxy_str.is_empty())
        .then(|| reqwest::NoProxy::from_string(no_proxy_str))
        .flatten();

    let attach_proxy = |mut p: reqwest::Proxy| -> reqwest::Proxy {
        if let Some(np) = no_proxy.clone() {
            p = p.no_proxy(Some(np));
        }
        p
    };

    let is_http_scheme = |u: &str| u.starts_with("http://") || u.starts_with("https://");

    let validate_proxy_url = |u: &str, kind: &str| -> Result<()> {
        if !is_http_scheme(u) {
            bail!(
                "Unsupported {kind} proxy scheme in '{u}': only http:// and https:// proxies are supported in this build"
            );
        }
        Ok(())
    };

    if !http_proxy.is_empty() {
        validate_proxy_url(http_proxy, "HTTP")?;
        let p = reqwest::Proxy::http(http_proxy).context("Invalid HTTP proxy URL")?;
        builder = builder.proxy(attach_proxy(p));
    }
    if !https_proxy.is_empty() {
        validate_proxy_url(https_proxy, "HTTPS")?;
        let p = reqwest::Proxy::https(https_proxy).context("Invalid HTTPS proxy URL")?;
        builder = builder.proxy(attach_proxy(p));
    }
    if http_proxy.is_empty() && https_proxy.is_empty() && !all_proxy.is_empty() {
        validate_proxy_url(all_proxy, "ALL")?;
        let p = reqwest::Proxy::all(all_proxy).context("Invalid ALL proxy URL")?;
        builder = builder.proxy(attach_proxy(p));
    }
    Ok(builder)
}

pub fn apply_system_pem_roots(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    static SYSTEM_PEM_BUNDLE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let pem_opt = SYSTEM_PEM_BUNDLE.get_or_init(|| {
        let mut candidates: Vec<std::path::PathBuf> = Vec::with_capacity(5);
        if let Some(env_path) = std::env::var_os("SSL_CERT_FILE") {
            if !env_path.is_empty() {
                candidates.push(std::path::PathBuf::from(env_path));
            }
        }
        for path in [
            "/etc/ssl/cert.pem",
            "/etc/ssl/certs/ca-certificates.crt",
            "/etc/pki/tls/certs/ca-bundle.crt",
            "/opt/homebrew/etc/ca-certificates/cert.pem",
        ] {
            candidates.push(std::path::PathBuf::from(path));
        }
        for cand in candidates {
            if let Ok(bytes) = std::fs::read(&cand) {
                if bytes.len() > 256
                    && reqwest::Certificate::from_pem_bundle(&bytes)
                        .is_ok_and(|certs| !certs.is_empty())
                {
                    return Some(bytes);
                }
            }
        }
        None
    });

    if let Some(pem_bytes) = pem_opt.as_deref() {
        if let Ok(certs) = reqwest::Certificate::from_pem_bundle(pem_bytes) {
            if !certs.is_empty() {
                return builder.tls_certs_only(certs);
            }
        }
    }
    builder
}

impl ProxyConfig {
    pub fn build_reqwest_client(&self, timeout_secs: u64) -> Result<reqwest::Client> {
        self.build_reqwest_client_with_connect_timeout(timeout_secs, 10)
    }

    pub fn build_reqwest_client_with_connect_timeout(
        &self,
        timeout_secs: u64,
        connect_timeout_secs: u64,
    ) -> Result<reqwest::Client> {
        let norm_timeout = timeout_secs.max(5);
        let norm_connect = connect_timeout_secs.max(3);
        let key = ClientPoolKey {
            http_proxy: self.http_proxy.trim().to_string(),
            https_proxy: self.https_proxy.trim().to_string(),
            all_proxy: self.all_proxy.trim().to_string(),
            no_proxy: self.no_proxy.trim().to_string(),
            timeout_secs: norm_timeout,
            connect_timeout_secs: norm_connect,
        };
        let pool =
            CLIENT_POOL.get_or_init(|| std::sync::RwLock::new(std::collections::HashMap::new()));
        if let Ok(guard) = pool.read() {
            if let Some(client) = guard.get(&key) {
                return Ok(client.clone());
            }
        }

        let builder = apply_system_pem_roots(
            reqwest::Client::builder()
                .timeout(Duration::from_secs(norm_timeout))
                .connect_timeout(Duration::from_secs(norm_connect))
                .pool_idle_timeout(Duration::from_secs(90))
                .tcp_keepalive(Duration::from_secs(30))
                .user_agent(DEFAULT_HTTP_USER_AGENT),
        );
        let builder = apply_proxy_settings(
            builder,
            &key.http_proxy,
            &key.https_proxy,
            &key.all_proxy,
            &key.no_proxy,
        )?;

        let client = builder.build().context("Failed to build HTTP client")?;
        if let Ok(mut guard) = pool.write() {
            if guard.len() >= MAX_CLIENT_POOL_SIZE {
                guard.clear();
            }
            guard.insert(key, client.clone());
        }
        Ok(client)
    }

    fn build_llm_reqwest_client_inner(&self) -> Result<reqwest::Client> {
        let builder = apply_system_pem_roots(
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::custom(|attempt| {
                    if attempt.previous().len() >= 5 {
                        return attempt.error("Too many HTTP redirects");
                    }
                    if attempt
                        .previous()
                        .last()
                        .is_some_and(|prev| prev.origin() != attempt.url().origin())
                    {
                        return attempt
                            .error("Refusing cross-origin redirect on authenticated LLM request");
                    }
                    attempt.follow()
                }))
                .connect_timeout(Duration::from_secs(10))
                .pool_idle_timeout(Duration::from_secs(90))
                .tcp_keepalive(Duration::from_secs(30)),
        );
        let builder = apply_proxy_settings(
            builder,
            self.http_proxy.trim(),
            self.https_proxy.trim(),
            self.all_proxy.trim(),
            self.no_proxy.trim(),
        )?;
        builder.build().context("Failed to build LLM HTTP client")
    }

    /// Builds an LLM streaming HTTP client honoring `http_proxy` / `https_proxy` / `all_proxy` /
    /// `no_proxy` while enforcing same-origin redirect guards on authenticated requests.
    pub fn build_llm_reqwest_client(&self) -> Result<reqwest::Client> {
        self.build_llm_reqwest_client_inner()
    }

    /// Builds a brand-new unpooled LLM HTTP client so half-open or dead keep-alive sockets are
    /// discarded before an automatic retry after a transport connection or header timeout failure.
    pub fn build_fresh_llm_reqwest_client(&self) -> Result<reqwest::Client> {
        self.build_llm_reqwest_client_inner()
    }
}

fn is_forbidden_v4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || ip.is_multicast()
        || octets[0] == 0
        || (octets[0] == 100 && (octets[1] & 0b1100_0000) == 64)
        || (octets[0] == 198 && matches!(octets[1], 18 | 19))
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 2)
        || (octets[0] == 198 && octets[1] == 51 && octets[2] == 100)
        || (octets[0] == 203 && octets[1] == 0 && octets[2] == 113)
        || octets[0] >= 240
}

fn is_forbidden_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_forbidden_v4(v4);
    }
    let seg = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00
        || (seg[0] & 0xffc0) == 0xfe80
        || (seg[0] & 0xffc0) == 0xfec0
        || (seg[0] == 0x2001 && seg[1] == 0x0db8)
}

pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_v4(v4),
        IpAddr::V6(v6) => is_forbidden_v6(v6),
    }
}

/// Validates that a URL uses public http(s) without embedded credentials,
/// local/internal hostnames, or forbidden/private/IPv4-mapped IPv6 literals.
pub fn validate_public_http_url(raw: &str) -> Result<reqwest::Url> {
    let parsed = reqwest::Url::parse(raw.trim()).context("Invalid URL")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("Only HTTP and HTTPS URLs are permitted");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("URL credentials are not allowed");
    }
    let Some(host) = parsed.host_str() else {
        bail!("URL host is missing");
    };
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() {
        bail!("URL host is missing");
    }
    if let Some(gate) = crate::control_plane::active_gateway_policy() {
        if gate.policy.mode != cnx_protocol::DeploymentMode::Standalone {
            if gate.locked {
                bail!("Managed deployment policy is locked; web fetch denied");
            }
            let network = &gate.policy.network;
            let trust = cnx_protocol::EndpointTrust::UntrustedModel;
            if let Ok(ip) = normalized.trim_matches(['[', ']']).parse::<IpAddr>() {
                let eval = network.evaluate_resolved(&normalized, &[ip], trust);
                if !eval.allowed {
                    bail!("Blocked by deployment network policy: {}", eval.reason);
                }
                return Ok(parsed);
            }
            let eval = network.evaluate_host(&normalized, trust);
            if !eval.allowed {
                bail!("Blocked by deployment network policy: {}", eval.reason);
            }
            if network.mode == cnx_protocol::NetworkMode::Standard
                && (normalized == "localhost"
                    || normalized == "metadata.google.internal"
                    || normalized.ends_with(".localhost")
                    || normalized.ends_with(".local")
                    || normalized.ends_with(".internal"))
            {
                bail!("Local or internal hosts are blocked");
            }
            return Ok(parsed);
        }
    }
    if normalized == "localhost"
        || normalized == "metadata.google.internal"
        || normalized.ends_with(".localhost")
        || normalized.ends_with(".local")
        || normalized.ends_with(".internal")
    {
        bail!("Local or internal hosts are blocked");
    }
    if let Ok(ip) = normalized.trim_matches(['[', ']']).parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            bail!("Private or loopback IP addresses are blocked");
        }
    }
    Ok(parsed)
}

/// Fetches a public HTTP(S) URL with async DNS resolution verification,
/// IP pinning (`resolve_to_addrs`) to prevent DNS rebinding, and per-hop redirect validation.
pub async fn fetch_public_url_guarded(
    raw_url: &str,
    proxy: Option<&ProxyConfig>,
    timeout_secs: u64,
    connect_timeout_secs: u64,
) -> Result<(reqwest::Url, reqwest::Response)> {
    const MAX_REDIRECTS: usize = 5;
    let proxy_cfg = proxy.cloned().unwrap_or_default();
    let http_proxy = proxy_cfg.http_proxy.trim().to_string();
    let https_proxy = proxy_cfg.https_proxy.trim().to_string();
    let all_proxy = proxy_cfg.all_proxy.trim().to_string();
    let no_proxy = proxy_cfg.no_proxy.trim().to_string();
    let has_transport_proxy =
        !http_proxy.is_empty() || !https_proxy.is_empty() || !all_proxy.is_empty();

    let norm_timeout = timeout_secs.max(5);
    let norm_connect = connect_timeout_secs.max(3);
    let mut current_raw = raw_url.trim().to_string();

    for hop in 0..=MAX_REDIRECTS {
        let validated = validate_public_http_url(&current_raw)?;
        let mut builder = apply_system_pem_roots(
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(norm_timeout))
                .connect_timeout(Duration::from_secs(norm_connect))
                .user_agent(DEFAULT_HTTP_USER_AGENT),
        );
        builder = apply_proxy_settings(builder, &http_proxy, &https_proxy, &all_proxy, &no_proxy)?;

        if !has_transport_proxy {
            let host_bare = validated
                .host_str()
                .context("URL host is missing")?
                .trim_matches(['[', ']'])
                .trim_end_matches('.');
            let port = validated
                .port_or_known_default()
                .context("Unknown URL port")?;
            if host_bare.parse::<IpAddr>().is_err() {
                let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host_bare, port))
                    .await
                    .with_context(|| format!("Failed to resolve host '{host_bare}'"))?
                    .collect();
                anyhow::ensure!(
                    !addrs.is_empty(),
                    "DNS lookup returned no addresses for '{host_bare}'"
                );
                if let Some(gate) = crate::control_plane::active_gateway_policy() {
                    if gate.policy.mode != cnx_protocol::DeploymentMode::Standalone {
                        if gate.locked {
                            bail!("Managed deployment policy is locked; web fetch denied");
                        }
                        let ips: Vec<IpAddr> = addrs.iter().map(SocketAddr::ip).collect();
                        let eval = gate.policy.network.evaluate_resolved(
                            host_bare,
                            &ips,
                            cnx_protocol::EndpointTrust::UntrustedModel,
                        );
                        anyhow::ensure!(
                            eval.allowed,
                            "Blocked by deployment network policy for '{}': {}",
                            host_bare,
                            eval.reason
                        );
                        let allowed_addrs: Vec<SocketAddr> = addrs
                            .into_iter()
                            .filter(|addr| eval.allowed_ips.contains(&addr.ip()))
                            .collect();
                        anyhow::ensure!(
                            !allowed_addrs.is_empty(),
                            "No policy-allowed addresses for '{}'",
                            host_bare
                        );
                        builder = builder.resolve_to_addrs(host_bare, &allowed_addrs);
                        let client = builder
                            .build()
                            .context("Failed to build guarded HTTP client")?;
                        let resp = client.get(validated.clone()).send().await?;
                        if resp.status().is_redirection() {
                            if hop == MAX_REDIRECTS {
                                bail!("Too many HTTP redirects (> {MAX_REDIRECTS})");
                            }
                            let loc = resp
                                .headers()
                                .get(reqwest::header::LOCATION)
                                .and_then(|v| v.to_str().ok())
                                .context("HTTP redirect response missing Location header")?;
                            let next_url = validated
                                .join(loc.trim())
                                .context("Invalid HTTP redirect Location URL")?;
                            current_raw = next_url.to_string();
                            continue;
                        }
                        return Ok((validated, resp));
                    }
                }
                for addr in &addrs {
                    anyhow::ensure!(
                        !is_forbidden_ip(addr.ip()),
                        "Blocked DNS resolution to private or loopback IP ({}) for '{}'",
                        addr.ip(),
                        host_bare
                    );
                }
                builder = builder.resolve_to_addrs(host_bare, &addrs);
            }
        }

        let client = builder
            .build()
            .context("Failed to build guarded HTTP client")?;
        let resp = client.get(validated.clone()).send().await?;
        if resp.status().is_redirection() {
            if hop == MAX_REDIRECTS {
                bail!("Too many HTTP redirects (> {MAX_REDIRECTS})");
            }
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .context("HTTP redirect response missing Location header")?;
            let next_url = validated
                .join(loc.trim())
                .context("Invalid HTTP redirect Location URL")?;
            current_raw = next_url.to_string();
            continue;
        }
        return Ok((validated, resp));
    }
    bail!("Too many HTTP redirects")
}

pub async fn read_response_text_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<String> {
    if let Some(len) = resp.content_length() {
        anyhow::ensure!(
            len <= max_bytes as u64,
            "HTTP response body ({len} bytes) exceeds {max_bytes}-byte limit"
        );
    }
    let cap = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map(|n| n.min(max_bytes))
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(cap);
    while let Some(chunk) = resp.chunk().await? {
        anyhow::ensure!(
            buf.len().saturating_add(chunk.len()) <= max_bytes,
            "HTTP response body exceeds {max_bytes}-byte limit"
        );
        buf.extend_from_slice(&chunk);
    }
    Ok(match String::from_utf8(buf) {
        Ok(s) => s,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    })
}

pub struct StagedDownload {
    temp_path: std::path::PathBuf,
    pub bytes_written: u64,
    pub sha256_hex: String,
    committed: bool,
}

impl StagedDownload {
    /// Returns true if the staged file begins with `<html` or `<!doctype html`.
    pub fn looks_like_html_file(&self) -> bool {
        use std::io::Read;
        let Ok(mut f) = std::fs::File::open(&self.temp_path) else {
            return false;
        };
        let mut buf = [0u8; 64];
        let Ok(n) = f.read(&mut buf) else {
            return false;
        };
        let head = String::from_utf8_lossy(&buf[..n]);
        looks_like_html_error_page(&head)
    }

    pub async fn commit(mut self, dest_path: &std::path::Path) -> Result<std::path::PathBuf> {
        tokio::fs::rename(&self.temp_path, dest_path)
            .await
            .with_context(|| {
                format!(
                    "Failed to finalize downloaded file {} -> {}",
                    self.temp_path.display(),
                    dest_path.display()
                )
            })?;
        self.committed = true;
        Ok(dest_path.to_path_buf())
    }
}

impl Drop for StagedDownload {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.temp_path);
        }
    }
}

static STAGED_DOWNLOAD_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn sanitize_part_stem(stem: &str) -> String {
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if clean.is_empty() {
        "download".to_string()
    } else {
        clean
    }
}

pub async fn stream_response_to_staged_file(
    mut resp: reqwest::Response,
    dest_dir: &std::path::Path,
    file_stem: &str,
    min_bytes: u64,
    max_bytes: u64,
) -> Result<StagedDownload> {
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncWriteExt;

    if let Some(len) = resp.content_length() {
        anyhow::ensure!(
            len <= max_bytes,
            "Download size ({len} bytes) exceeds {max_bytes}-byte limit"
        );
    }
    tokio::fs::create_dir_all(dest_dir).await?;
    let seq = STAGED_DOWNLOAD_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part_name = format!(
        ".{}.{}-{}.part",
        sanitize_part_stem(file_stem),
        std::process::id(),
        seq
    );
    let temp_path = dest_dir.join(part_name);
    let mut staged = StagedDownload {
        temp_path,
        bytes_written: 0,
        sha256_hex: String::new(),
        committed: false,
    };

    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged.temp_path)
        .await?;
    let mut writer = tokio::io::BufWriter::with_capacity(64 * 1024, file);
    let mut hasher = Sha256::new();

    while let Some(chunk) = resp.chunk().await? {
        let next = staged
            .bytes_written
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| anyhow::anyhow!("Download byte count overflow"))?;
        anyhow::ensure!(
            next <= max_bytes,
            "Download exceeded maximum allowed size of {max_bytes} bytes"
        );
        hasher.update(&chunk);
        writer.write_all(&chunk).await?;
        staged.bytes_written = next;
    }
    writer.flush().await?;
    let file = writer.into_inner();
    file.sync_all().await?;
    drop(file);

    anyhow::ensure!(
        staged.bytes_written >= min_bytes,
        "Downloaded file looks truncated ({} bytes < {min_bytes} minimum)",
        staged.bytes_written
    );

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    staged.sha256_hex = hex;
    Ok(staged)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirrorProbeResult {
    pub label: String,
    pub mirror_prefix: Option<String>,
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
}

/// Concurrently probe direct GitHub connectivity and all configured/built-in `gh-proxy`
/// mirrors, updating the process-wide mirror health cache with the fastest working node.
pub async fn probe_github_mirrors(proxy: &ProxyConfig) -> Vec<MirrorProbeResult> {
    let client = match proxy.build_reqwest_client_with_connect_timeout(5, 4) {
        Ok(c) => c,
        Err(err) => {
            return vec![MirrorProbeResult {
                label: "HTTP Client".to_string(),
                mirror_prefix: None,
                reachable: false,
                latency_ms: None,
                error: Some(err.to_string()),
            }];
        }
    };

    let mut targets: Vec<(String, Option<String>, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let mut push_target = |label: String, prefix: Option<String>, url: String| {
        if seen.insert(url.clone()) {
            targets.push((label, prefix, url));
        }
    };

    push_target(
        "Direct (github.com)".to_string(),
        None,
        MIRROR_PROBE_TARGET_URL.to_string(),
    );

    let custom = normalize_mirror_prefix(&proxy.gh_clone_proxy);
    if !custom.is_empty() {
        let custom_url = prefix_github_url(&custom, MIRROR_PROBE_TARGET_URL);
        push_target(format!("Custom ({custom})"), Some(custom), custom_url);
    }

    for &mirror in DEFAULT_GH_PROXY_MIRRORS {
        let norm = normalize_mirror_prefix(mirror);
        let url = prefix_github_url(&norm, MIRROR_PROBE_TARGET_URL);
        push_target(norm.clone(), Some(norm), url);
    }

    let mut set = tokio::task::JoinSet::new();
    for (idx, (label, mirror_prefix, url)) in targets.into_iter().enumerate() {
        let c = client.clone();
        set.spawn(async move {
            let start = Instant::now();
            let outcome = match c.get(&url).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        Err(format!("HTTP {status}"))
                    } else {
                        match read_response_text_bounded(resp, 64 * 1024).await {
                            Ok(body) if body.trim().is_empty() => Err("Empty response".to_string()),
                            Ok(body) if looks_like_html_error_page(&body) => {
                                Err("Returned HTML error page".to_string())
                            }
                            Ok(_) => Ok(start.elapsed().as_millis() as u64),
                            Err(err) => Err(err.to_string()),
                        }
                    }
                }
                Err(err) => Err(err.to_string()),
            };
            let res = match outcome {
                Ok(ms) => MirrorProbeResult {
                    label,
                    mirror_prefix,
                    reachable: true,
                    latency_ms: Some(ms),
                    error: None,
                },
                Err(err) => MirrorProbeResult {
                    label,
                    mirror_prefix,
                    reachable: false,
                    latency_ms: None,
                    error: Some(err),
                },
            };
            (idx, res)
        });
    }

    let mut collected = Vec::new();
    while let Some(joined) = set.join_next().await {
        if let Ok((_idx, item)) = joined {
            collected.push(item);
        }
    }

    collected.sort_by(|a, b| match (a.reachable, b.reachable) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => a
            .latency_ms
            .unwrap_or(u64::MAX)
            .cmp(&b.latency_ms.unwrap_or(u64::MAX)),
        (false, false) => a.label.cmp(&b.label),
    });

    if let Some(direct) = collected.iter().find(|r| r.mirror_prefix.is_none()) {
        if direct.reachable {
            record_github_direct_reachable();
        } else {
            record_github_direct_unreachable();
        }
    }
    if let Some(best_mirror) = collected
        .iter()
        .find(|r| r.reachable && r.mirror_prefix.is_some())
    {
        if let Some(prefix) = best_mirror.mirror_prefix.as_deref() {
            record_github_mirror_success(prefix);
        }
    }

    collected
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
        assert!(envs
            .iter()
            .any(|(k, v)| *k == "HTTPS_PROXY" && *v == Some("http://127.0.0.1:7890".as_ref())));
        assert!(envs
            .iter()
            .any(|(k, v)| *k == "ALL_PROXY" && *v == Some("socks5://127.0.0.1:1080".as_ref())));
    }

    #[test]
    fn builds_ordered_github_candidates_with_opt_in_gh_proxy_fallbacks() {
        let empty = ProxyConfig::default();
        let default_candidates = empty
            .github_url_candidates("https://raw.githubusercontent.com/a/b/main/marketplace.json");
        assert_eq!(
            default_candidates,
            vec!["https://raw.githubusercontent.com/a/b/main/marketplace.json"]
        );

        let opted_in = ProxyConfig {
            gh_clone_proxy: "https://gh-proxy.com".into(),
            enable_builtin_gh_mirrors: true,
            ..Default::default()
        };
        let custom_candidates = opted_in.github_url_candidates("https://github.com/org/repo.git");
        assert_eq!(
            custom_candidates[0],
            "https://gh-proxy.com/https://github.com/org/repo.git"
        );
        assert_eq!(custom_candidates[1], "https://github.com/org/repo.git");
        assert!(custom_candidates
            .contains(&"https://ghfast.top/https://github.com/org/repo.git".into()));

        assert_eq!(
            opted_in.github_url_candidates("git@github.com:org/repo.git"),
            vec!["git@github.com:org/repo.git"]
        );
    }

    #[test]
    fn validate_public_http_url_blocks_ipv4_mapped_and_trailing_dot_bypass() {
        assert!(validate_public_http_url("http://[::ffff:127.0.0.1]/").is_err());
        assert!(validate_public_http_url("http://[::ffff:169.254.169.254]/latest").is_err());
        assert!(validate_public_http_url("http://localhost./").is_err());
        assert!(validate_public_http_url("http://metadata.google.internal./").is_err());
        assert!(validate_public_http_url("https://doc.rust-lang.org/std/").is_ok());
    }

    #[test]
    fn reuses_cached_clients_per_proxy_and_timeout_key() {
        let a = default_http_client(15, 10).unwrap();
        let b = default_http_client(15, 10).unwrap();
        drop((a, b));
        let cfg = ProxyConfig {
            http_proxy: "http://127.0.0.1:7890".into(),
            ..Default::default()
        };
        assert!(cfg.build_reqwest_client_with_connect_timeout(20, 5).is_ok());
        assert!(cfg.build_reqwest_client_with_connect_timeout(20, 5).is_ok());
    }

    async fn serve_single_http_response(body: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut raw = Vec::new();
                let mut req_buf = [0u8; 1024];
                while let Ok(n) = stream.read(&mut req_buf).await {
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&req_buf[..n]);
                    if raw.windows(4).any(|w| w == b"\r\n\r\n") || raw.len() >= 16384 {
                        break;
                    }
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            }
        });
        format!("http://{addr}/payload")
    }

    #[tokio::test]
    async fn bounded_text_read_and_staged_download_enforce_limits_and_cleanup() {
        let client = default_http_client(10, 5).unwrap();

        let ok_url = serve_single_http_response(b"hello world".to_vec()).await;
        let resp = client.get(&ok_url).send().await.unwrap();
        assert_eq!(
            read_response_text_bounded(resp, 64).await.unwrap(),
            "hello world"
        );

        let big_url = serve_single_http_response(vec![b'x'; 128]).await;
        let resp = client.get(&big_url).send().await.unwrap();
        assert!(read_response_text_bounded(resp, 32).await.is_err());

        let dir = tempfile::tempdir().unwrap();
        let stage_url = serve_single_http_response(b"abc".to_vec()).await;
        let resp = client.get(&stage_url).send().await.unwrap();
        let staged = stream_response_to_staged_file(resp, dir.path(), "model.bin", 1, 1024)
            .await
            .unwrap();
        assert_eq!(staged.bytes_written, 3);
        assert_eq!(
            staged.sha256_hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let dest = dir.path().join("model.bin");
        staged.commit(&dest).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");

        // Uncommitted staged download removes its `.part` file on drop.
        let drop_url = serve_single_http_response(b"discard-me".to_vec()).await;
        let resp = client.get(&drop_url).send().await.unwrap();
        let uncommitted = stream_response_to_staged_file(resp, dir.path(), "temp.bin", 1, 1024)
            .await
            .unwrap();
        let temp_path = uncommitted.temp_path.clone();
        assert!(temp_path.exists());
        drop(uncommitted);
        assert!(!temp_path.exists());
    }

    static TEST_HEALTH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn html_detection_and_huggingface_mirror_candidates_work() {
        let _guard = TEST_HEALTH_LOCK.lock().unwrap();
        clear_mirror_health_cache();

        assert!(looks_like_html_error_page("  <!DOCTYPE html><html></html>"));
        assert!(looks_like_html_error_page("<HTML><head></head></HTML>"));
        assert!(!looks_like_html_error_page("[package]\nname = \"demo\"\n"));

        let hf_url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin";
        assert!(is_huggingface_url(hf_url));
        assert!(!is_huggingface_url("https://github.com/org/repo"));

        let default_cfg = ProxyConfig::default();
        assert_eq!(default_cfg.huggingface_url_candidates(hf_url), vec![hf_url]);

        let mirror_cfg = ProxyConfig {
            enable_builtin_gh_mirrors: true,
            ..Default::default()
        };
        assert_eq!(
            mirror_cfg.huggingface_url_candidates(hf_url),
            vec![
                hf_url.to_string(),
                "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin"
                    .to_string()
            ]
        );

        record_github_direct_unreachable();
        assert_eq!(
            mirror_cfg.huggingface_url_candidates(hf_url),
            vec![
                "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin"
                    .to_string(),
                hf_url.to_string(),
            ]
        );
        clear_mirror_health_cache();
    }

    #[test]
    fn prioritized_candidates_adapt_to_mirror_health_without_mutating_pure_candidates() {
        let _guard = TEST_HEALTH_LOCK.lock().unwrap();
        clear_mirror_health_cache();

        let cfg = ProxyConfig {
            enable_builtin_gh_mirrors: true,
            ..Default::default()
        };
        let raw = "https://github.com/org/repo.git";

        // Pure method always keeps direct first.
        assert_eq!(cfg.github_url_candidates(raw)[0], raw);

        // Mark direct unreachable and ghfast.top as working mirror.
        record_candidate_outcome(raw, raw, false);
        record_candidate_outcome(
            raw,
            "https://ghfast.top/https://github.com/org/repo.git",
            true,
        );

        let prioritized = cfg.github_url_candidates_prioritized(raw);
        assert_eq!(
            prioritized[0],
            "https://ghfast.top/https://github.com/org/repo.git"
        );
        assert_eq!(prioritized.last().map(String::as_str), Some(raw));

        // Pure method remains untouched.
        assert_eq!(cfg.github_url_candidates(raw)[0], raw);

        clear_mirror_health_cache();
    }
}
