#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use crate::i18n::Language;
use std::fmt;
use std::path::{Path, PathBuf};

pub const COREUTILS_DIR_NAME: &str = "coreutils";
pub const COREUTILS_EXE_NAME: &str = "coreutils.exe";
pub const COREUTILS_BIN_DIR: &str = "bin";
pub const COREUTILS_VERSION: &str = "2026.9.3";
pub const COREUTILS_REPO_URL: &str = "https://github.com/microsoft/coreutils";

pub const PWSH_MIN_SUPPORTED: (u32, u32) = (7, 4);
pub const PWSH_RECOMMENDED: (u32, u32) = (7, 6);
pub const PWSH_WINGET_INSTALL_CMD: &str =
    "winget install --id Microsoft.PowerShell --source winget";
pub const PWSH_WINGET_UPGRADE_CMD: &str =
    "winget upgrade --id Microsoft.PowerShell --source winget";
pub const PWSH_DOWNLOAD_URL: &str = "https://github.com/PowerShell/PowerShell/releases/latest";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Parse a PowerShell version string such as `"5.1.22621.4391"`, `"7.4.6"`, or `"7.6.0-preview.1"`.
pub fn parse_powershell_version(raw: &str) -> Option<SemVer> {
    let token = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .split(['-', '+', ' '])
        .next()?
        .trim();
    if token.is_empty() {
        return None;
    }
    let mut parts = token.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = match parts.next() {
        Some(part) => part.parse::<u32>().ok()?,
        None => 0,
    };
    Some(SemVer::new(major, minor, patch))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerShellStatusKind {
    UpToDate,
    OutdatedPwsh7,
    LegacyWindowsPowerShellOnly,
    NotDetected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerShellInfo {
    pub pwsh_version: Option<SemVer>,
    pub windows_powershell_version: Option<SemVer>,
    pub kind: PowerShellStatusKind,
}

impl PowerShellInfo {
    pub fn not_detected() -> Self {
        Self {
            pwsh_version: None,
            windows_powershell_version: None,
            kind: PowerShellStatusKind::NotDetected,
        }
    }

    pub fn classify(pwsh: Option<SemVer>, win_ps: Option<SemVer>) -> Self {
        let kind = match pwsh {
            Some(ver) => {
                if ver.major > PWSH_RECOMMENDED.0
                    || (ver.major == PWSH_RECOMMENDED.0 && ver.minor >= PWSH_RECOMMENDED.1)
                {
                    PowerShellStatusKind::UpToDate
                } else {
                    PowerShellStatusKind::OutdatedPwsh7
                }
            }
            None if win_ps.is_some() => PowerShellStatusKind::LegacyWindowsPowerShellOnly,
            None => PowerShellStatusKind::NotDetected,
        };
        Self {
            pwsh_version: pwsh,
            windows_powershell_version: win_ps,
            kind,
        }
    }

    pub fn needs_upgrade_notice(&self) -> bool {
        matches!(
            self.kind,
            PowerShellStatusKind::LegacyWindowsPowerShellOnly | PowerShellStatusKind::OutdatedPwsh7
        )
    }

    pub fn upgrade_command(&self) -> &'static str {
        if self.pwsh_version.is_some() {
            PWSH_WINGET_UPGRADE_CMD
        } else {
            PWSH_WINGET_INSTALL_CMD
        }
    }

    pub fn banner_message(&self, language: Language) -> Option<String> {
        match self.kind {
            PowerShellStatusKind::LegacyWindowsPowerShellOnly => {
                let ver = self
                    .windows_powershell_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "5.x".to_string());
                Some(match language {
                    Language::Chinese => format!(
                        "检测到当前仅安装 Windows PowerShell {ver}；建议升级到最新 PowerShell 7（推荐 {}.{}+）以完整兼容 Coreutils。",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                    Language::English => format!(
                        "Only Windows PowerShell {ver} detected; upgrade to the latest PowerShell 7 ({}.{}+ recommended) for full Coreutils support.",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                })
            }
            PowerShellStatusKind::OutdatedPwsh7 => {
                let ver = self.pwsh_version.unwrap_or_else(|| SemVer::new(7, 0, 0));
                let below_min = ver.major < PWSH_MIN_SUPPORTED.0
                    || (ver.major == PWSH_MIN_SUPPORTED.0 && ver.minor < PWSH_MIN_SUPPORTED.1);
                Some(match (language, below_min) {
                    (Language::Chinese, true) => format!(
                        "当前 PowerShell 版本为 {ver}（Coreutils 需要 {}.{}+），建议升级至 {}.{}+ 最新版。",
                        PWSH_MIN_SUPPORTED.0,
                        PWSH_MIN_SUPPORTED.1,
                        PWSH_RECOMMENDED.0,
                        PWSH_RECOMMENDED.1
                    ),
                    (Language::English, true) => format!(
                        "PowerShell {ver} is installed (Coreutils requires {}.{}+); upgrade to PowerShell {}.{}+ (latest).",
                        PWSH_MIN_SUPPORTED.0,
                        PWSH_MIN_SUPPORTED.1,
                        PWSH_RECOMMENDED.0,
                        PWSH_RECOMMENDED.1
                    ),
                    (Language::Chinese, false) => format!(
                        "当前 PowerShell 版本为 {ver}，建议升级至 {}.{}+ 最新版以支持 ~ 路径展开和完整 Coreutils 兼容性。",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                    (Language::English, false) => format!(
                        "PowerShell {ver} is installed; upgrade to PowerShell {}.{}+ (latest) for ~ expansion and full Coreutils compatibility.",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                })
            }
            PowerShellStatusKind::UpToDate | PowerShellStatusKind::NotDetected => None,
        }
    }

    pub fn status_summary(&self, language: Language) -> String {
        match self.kind {
            PowerShellStatusKind::UpToDate => {
                let ver = self
                    .pwsh_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| format!("{}.{}+", PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1));
                match language {
                    Language::Chinese => format!("已安装 PowerShell {ver}（已是推荐版本）"),
                    Language::English => format!("PowerShell {ver} installed (recommended)"),
                }
            }
            PowerShellStatusKind::OutdatedPwsh7 => {
                let ver = self
                    .pwsh_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "7.x".to_string());
                match language {
                    Language::Chinese => format!(
                        "当前 PowerShell {ver}，建议升级到 PowerShell {}.{}+ 最新版",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                    Language::English => format!(
                        "PowerShell {ver} detected; upgrade to PowerShell {}.{}+ (latest) recommended",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                }
            }
            PowerShellStatusKind::LegacyWindowsPowerShellOnly => {
                let ver = self
                    .windows_powershell_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "5.x".to_string());
                match language {
                    Language::Chinese => format!(
                        "仅检测到 Windows PowerShell {ver}，建议升级到 PowerShell 7（{}.{}+ 最新版）",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                    Language::English => format!(
                        "Windows PowerShell {ver} only; upgrade to PowerShell 7 ({}.{}+ latest) recommended",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                }
            }
            PowerShellStatusKind::NotDetected => match language {
                Language::Chinese => "正在检测或未检测到 PowerShell".to_string(),
                Language::English => "PowerShell not detected".to_string(),
            },
        }
    }

    pub fn cli_upgrade_hint(&self) -> Option<String> {
        let message = self.banner_message(Language::Chinese)?;
        let arch = current_pwsh_windows_arch_slug();
        let default_proxy = cnx_runtime::ProxyConfig::default();
        let mirror_url =
            pwsh_browser_mirror_msi_url(PWSH_FALLBACK_MSI_VERSION, arch, &default_proxy);
        let mirror_cmd =
            pwsh_domestic_install_command(PWSH_FALLBACK_MSI_VERSION, arch, &default_proxy);
        Some(format!(
            "{message}\n  · 国内镜像直链 (.msi): {mirror_url}\n  · PowerShell 一键安装: {mirror_cmd}"
        ))
    }
}

pub const PWSH_FALLBACK_MSI_VERSION: &str = "7.6.11";
pub const PWSH_FALLBACK_WIN_X64_SHA256: &str =
    "630c66f5d33cc658b30a3d1df597da9a02324a8704f4a912d20a99a09ab9db87";
pub const PWSH_FALLBACK_WIN_ARM64_SHA256: &str =
    "acb5b9c62d4ee060a62421e6fb1e862707a34ae1e850f989691f0fc3477aa72b";
pub const PWSH_FALLBACK_WIN_X86_SHA256: &str =
    "adcc6560d7367c7c09880d1e41856859785edffcf3f9f5cd39985bfda74401d6";

const MSI_OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PwshDownloadOutcome {
    pub installer_path: PathBuf,
    pub version: String,
    pub filename: String,
    pub used_url: String,
}

pub fn pwsh_windows_arch_slug(arch: &str) -> &'static str {
    match arch.trim().to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" => "arm64",
        "x86" | "i686" | "i586" => "x86",
        _ => "x64",
    }
}

pub fn current_pwsh_windows_arch_slug() -> &'static str {
    pwsh_windows_arch_slug(std::env::consts::ARCH)
}

fn clean_pwsh_version_tag(version: &str) -> &str {
    version.trim().trim_start_matches(['v', 'V'])
}

fn pwsh_releases_base_url() -> &'static str {
    PWSH_DOWNLOAD_URL
        .strip_suffix("/latest")
        .unwrap_or(PWSH_DOWNLOAD_URL)
}

pub fn pwsh_metadata_raw_url() -> String {
    let repo_path = pwsh_releases_base_url()
        .strip_prefix("https://github.com/")
        .and_then(|s| s.strip_suffix("/releases"))
        .unwrap_or("PowerShell/PowerShell");
    format!("https://raw.githubusercontent.com/{repo_path}/master/tools/metadata.json")
}

pub fn pwsh_msi_filename(version: &str, arch: &str) -> String {
    let ver = clean_pwsh_version_tag(version);
    let slug = pwsh_windows_arch_slug(arch);
    format!("PowerShell-{ver}-win-{slug}.msi")
}

pub fn pwsh_msi_github_url(version: &str, arch: &str) -> String {
    let ver = clean_pwsh_version_tag(version);
    let filename = pwsh_msi_filename(ver, arch);
    let base = pwsh_releases_base_url();
    format!("{base}/download/v{ver}/{filename}")
}

pub fn pwsh_hashes_github_url(version: &str) -> String {
    let ver = clean_pwsh_version_tag(version);
    let base = pwsh_releases_base_url();
    format!("{base}/download/v{ver}/hashes.sha256")
}

fn wrap_with_gh_mirror_prefix(prefix: &str, raw_url: &str) -> String {
    let p = prefix.trim();
    let u = raw_url.trim();
    if p.is_empty() || u.starts_with(p) {
        return u.to_string();
    }
    if p.ends_with('/') {
        format!("{p}{u}")
    } else {
        format!("{p}/{u}")
    }
}

/// Build ordered candidate URLs for a PowerShell GitHub asset, always enabling
/// built-in `gh-proxy` mirrors so mainland China users get zero-config acceleration
/// even when `ProxyConfig` has not been customized.
pub fn build_pwsh_mirror_candidates(
    raw_url: &str,
    proxy: &cnx_runtime::ProxyConfig,
    prefer_domestic_mirror: bool,
) -> Vec<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if !cnx_runtime::proxy::is_github_web_url(trimmed) {
        return vec![trimmed.to_string()];
    }

    let mut out = Vec::with_capacity(2 + cnx_runtime::proxy::DEFAULT_GH_PROXY_MIRRORS.len());
    let mut push_unique = |cand: String| {
        if !cand.is_empty() && !out.iter().any(|existing| existing == &cand) {
            out.push(cand);
        }
    };

    if !proxy.gh_clone_proxy.trim().is_empty() {
        push_unique(wrap_with_gh_mirror_prefix(&proxy.gh_clone_proxy, trimmed));
    }
    if let Some(pref) = cnx_runtime::proxy::preferred_github_mirror() {
        push_unique(wrap_with_gh_mirror_prefix(&pref, trimmed));
    }

    let mirror_first = prefer_domestic_mirror
        || !proxy.gh_clone_proxy.trim().is_empty()
        || cnx_runtime::proxy::is_github_direct_marked_unreachable();

    if mirror_first {
        for mirror in cnx_runtime::proxy::DEFAULT_GH_PROXY_MIRRORS {
            push_unique(wrap_with_gh_mirror_prefix(mirror, trimmed));
        }
        push_unique(trimmed.to_string());
    } else {
        push_unique(trimmed.to_string());
        for mirror in cnx_runtime::proxy::DEFAULT_GH_PROXY_MIRRORS {
            push_unique(wrap_with_gh_mirror_prefix(mirror, trimmed));
        }
    }
    out
}

/// Returns a browser-ready `gh-proxy`-accelerated direct `.msi` download URL.
///
/// `gh-proxy` nodes proxy binary release asset URLs rather than interactive GitHub
/// `/releases/latest` HTML pages, so wrapping the architecture-matched `.msi` URL
/// guarantees that domestic browsers immediately download the package.
pub fn pwsh_browser_mirror_msi_url(
    version: &str,
    arch: &str,
    proxy: &cnx_runtime::ProxyConfig,
) -> String {
    let raw_msi = pwsh_msi_github_url(version, arch);
    if !proxy.gh_clone_proxy.trim().is_empty() {
        return wrap_with_gh_mirror_prefix(&proxy.gh_clone_proxy, &raw_msi);
    }
    if let Some(pref) = cnx_runtime::proxy::preferred_github_mirror() {
        return wrap_with_gh_mirror_prefix(&pref, &raw_msi);
    }
    if let Some(first_mirror) = cnx_runtime::proxy::DEFAULT_GH_PROXY_MIRRORS.first() {
        return wrap_with_gh_mirror_prefix(first_mirror, &raw_msi);
    }
    raw_msi
}

/// Build mirror-only candidate URLs excluding raw `github.com` so mainland China
/// downloads never stall or report errors against unreachable `github.com` endpoints.
pub fn build_pwsh_domestic_only_candidates(
    raw_url: &str,
    proxy: &cnx_runtime::ProxyConfig,
) -> Vec<String> {
    let trimmed = raw_url.trim();
    let all = build_pwsh_mirror_candidates(trimmed, proxy, true);
    let mirrors_only: Vec<String> = all
        .iter()
        .filter(|u| u.as_str() != trimmed)
        .cloned()
        .collect();
    if mirrors_only.is_empty() {
        all
    } else {
        mirrors_only
    }
}

/// Returns a one-line PowerShell 5.1+ command that downloads the architecture-matched
/// PowerShell 7 `.msi` package directly via `gh-proxy` and launches `msiexec.exe`.
pub fn pwsh_domestic_install_command(
    version: &str,
    arch: &str,
    proxy: &cnx_runtime::ProxyConfig,
) -> String {
    let ver = clean_pwsh_version_tag(version);
    let filename = pwsh_msi_filename(ver, arch);
    let url = pwsh_browser_mirror_msi_url(ver, arch, proxy);
    format!(
        "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; $u='{url}'; $f=\"$env:TEMP\\{filename}\"; Invoke-WebRequest -UseBasicParsing -Uri $u -OutFile $f; Start-Process msiexec.exe -ArgumentList '/i', $f"
    )
}

/// Extract the latest PowerShell 7.6 LTS version from `tools/metadata.json`
/// (`LTSReleaseTag` string or array), clamped so a stale mirror cannot downgrade
/// below `PWSH_FALLBACK_MSI_VERSION`.
pub fn parse_pwsh_lts_msi_version_from_metadata(json_text: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(json_text.trim()).ok()?;
    let mut tags: Vec<String> = Vec::new();
    match val.get("LTSReleaseTag") {
        Some(serde_json::Value::String(s)) => tags.push(s.clone()),
        Some(serde_json::Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    tags.push(s.to_string());
                }
            }
        }
        _ => {}
    }

    let fallback_sv =
        parse_powershell_version(PWSH_FALLBACK_MSI_VERSION).unwrap_or(SemVer::new(7, 6, 11));
    let mut best: Option<(SemVer, String)> = None;
    for raw_tag in tags {
        let clean = clean_pwsh_version_tag(&raw_tag);
        if clean.contains('-') {
            continue;
        }
        let Some(sv) = parse_powershell_version(clean) else {
            continue;
        };
        if sv.major == 7
            && sv.minor == 6
            && sv >= fallback_sv
            && best.as_ref().is_none_or(|(cur, _)| sv > *cur)
        {
            best = Some((sv, sv.to_string()));
        }
    }
    best.map(|(_, ver)| ver)
}

/// Decode upstream `hashes.sha256` bytes (supports UTF-16LE/BE BOM and UTF-8).
pub fn decode_checksum_manifest_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_be_bytes)
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.len() >= 4 && bytes.len().is_multiple_of(2) && bytes[1] == 0 && bytes[3] == 0 {
        let u16s: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(stripped).into_owned()
}

pub fn lookup_pwsh_sha256(manifest_text: &str, filename: &str) -> Option<String> {
    let target = filename.trim();
    for line in manifest_text.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name_part) = parts.next() else {
            continue;
        };
        let clean_name = name_part.trim_start_matches('*');
        let base_name = clean_name.rsplit(['/', '\\']).next().unwrap_or(clean_name);
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && base_name.eq_ignore_ascii_case(target)
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn fallback_pinned_pwsh_sha256(version: &str, arch: &str) -> Option<String> {
    if clean_pwsh_version_tag(version) != PWSH_FALLBACK_MSI_VERSION {
        return None;
    }
    match pwsh_windows_arch_slug(arch) {
        "x64" => Some(PWSH_FALLBACK_WIN_X64_SHA256.to_string()),
        "arm64" => Some(PWSH_FALLBACK_WIN_ARM64_SHA256.to_string()),
        "x86" => Some(PWSH_FALLBACK_WIN_X86_SHA256.to_string()),
        _ => None,
    }
}

pub fn has_valid_msi_ole_header(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 8];
    file.read_exact(&mut header).is_ok() && header == MSI_OLE_MAGIC
}

async fn resolve_latest_pwsh_msi_version(
    proxy: &cnx_runtime::ProxyConfig,
    prefer_domestic_mirror: bool,
) -> String {
    let Ok(client) = proxy.build_reqwest_client_with_connect_timeout(6, 3) else {
        return PWSH_FALLBACK_MSI_VERSION.to_string();
    };
    let raw_meta_url = pwsh_metadata_raw_url();
    let candidates = build_pwsh_mirror_candidates(&raw_meta_url, proxy, prefer_domestic_mirror);
    for url in &candidates {
        let Ok(resp) = client.get(url).send().await else {
            cnx_runtime::proxy::record_candidate_outcome(&raw_meta_url, url, false);
            continue;
        };
        if !resp.status().is_success() {
            cnx_runtime::proxy::record_candidate_outcome(&raw_meta_url, url, false);
            continue;
        }
        let Ok(body) = cnx_runtime::proxy::read_response_text_bounded(resp, 64 * 1024).await else {
            cnx_runtime::proxy::record_candidate_outcome(&raw_meta_url, url, false);
            continue;
        };
        if cnx_runtime::proxy::looks_like_html_error_page(&body) {
            cnx_runtime::proxy::record_candidate_outcome(&raw_meta_url, url, false);
            continue;
        }
        if let Some(ver) = parse_pwsh_lts_msi_version_from_metadata(&body) {
            cnx_runtime::proxy::record_candidate_outcome(&raw_meta_url, url, true);
            return ver;
        }
    }
    PWSH_FALLBACK_MSI_VERSION.to_string()
}

async fn fetch_pwsh_expected_sha256(
    version: &str,
    filename: &str,
    arch: &str,
    proxy: &cnx_runtime::ProxyConfig,
    prefer_domestic_mirror: bool,
) -> Option<String> {
    let raw_hashes_url = pwsh_hashes_github_url(version);
    if let Ok(client) = proxy.build_reqwest_client_with_connect_timeout(10, 4) {
        let candidates =
            build_pwsh_mirror_candidates(&raw_hashes_url, proxy, prefer_domestic_mirror);
        for url in &candidates {
            let Ok(mut resp) = client.get(url).send().await else {
                cnx_runtime::proxy::record_candidate_outcome(&raw_hashes_url, url, false);
                continue;
            };
            if !resp.status().is_success() {
                cnx_runtime::proxy::record_candidate_outcome(&raw_hashes_url, url, false);
                continue;
            }
            let mut raw_bytes = Vec::with_capacity(8192);
            let mut ok = true;
            while let Ok(Some(chunk)) = resp.chunk().await {
                if raw_bytes.len().saturating_add(chunk.len()) > 256 * 1024 {
                    ok = false;
                    break;
                }
                raw_bytes.extend_from_slice(&chunk);
            }
            if !ok || raw_bytes.is_empty() {
                cnx_runtime::proxy::record_candidate_outcome(&raw_hashes_url, url, false);
                continue;
            }
            let decoded = decode_checksum_manifest_bytes(&raw_bytes);
            if cnx_runtime::proxy::looks_like_html_error_page(&decoded) {
                cnx_runtime::proxy::record_candidate_outcome(&raw_hashes_url, url, false);
                continue;
            }
            if let Some(sha) = lookup_pwsh_sha256(&decoded, filename) {
                cnx_runtime::proxy::record_candidate_outcome(&raw_hashes_url, url, true);
                return Some(sha);
            }
        }
    }
    fallback_pinned_pwsh_sha256(version, arch)
}

/// Download the architecture-matched PowerShell 7.6 LTS `.msi` package via `gh-proxy`
/// multi-mirror acceleration, validating official `hashes.sha256` and MSI OLE magic bytes.
pub async fn download_pwsh_msi_with_mirrors(
    dest_dir: &Path,
    arch: &str,
    proxy: &cnx_runtime::ProxyConfig,
    prefer_domestic_mirror: bool,
) -> anyhow::Result<PwshDownloadOutcome> {
    let mut effective_proxy = proxy.clone();
    effective_proxy.enable_builtin_gh_mirrors = true;

    let (version, filename, raw_msi_url, expected_sha, candidates) = if prefer_domestic_mirror {
        let ver = PWSH_FALLBACK_MSI_VERSION.to_string();
        let fname = pwsh_msi_filename(&ver, arch);
        let raw_url = pwsh_msi_github_url(&ver, arch);
        let sha = fallback_pinned_pwsh_sha256(&ver, arch);
        let cands = build_pwsh_domestic_only_candidates(&raw_url, &effective_proxy);
        (ver, fname, raw_url, sha, cands)
    } else {
        let ver = resolve_latest_pwsh_msi_version(&effective_proxy, false).await;
        let fname = pwsh_msi_filename(&ver, arch);
        let raw_url = pwsh_msi_github_url(&ver, arch);
        let sha = fetch_pwsh_expected_sha256(&ver, &fname, arch, &effective_proxy, false).await;
        let cands = build_pwsh_mirror_candidates(&raw_url, &effective_proxy, false);
        (ver, fname, raw_url, sha, cands)
    };

    download_pwsh_msi_from_candidates(
        dest_dir,
        &version,
        &filename,
        &raw_msi_url,
        &candidates,
        expected_sha.as_deref(),
        &effective_proxy,
        1024 * 1024,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn download_pwsh_msi_from_candidates(
    dest_dir: &Path,
    version: &str,
    filename: &str,
    raw_msi_url: &str,
    candidates: &[String],
    expected_sha256: Option<&str>,
    proxy: &cnx_runtime::ProxyConfig,
    min_bytes: u64,
) -> anyhow::Result<PwshDownloadOutcome> {
    tokio::fs::create_dir_all(dest_dir).await?;
    let client = proxy.build_reqwest_client_with_connect_timeout(300, 8)?;
    let dest_path = dest_dir.join(filename);
    let mut errors = Vec::new();

    for url in candidates {
        let resp = match client.get(url).send().await {
            Ok(r) => r,
            Err(err) => {
                cnx_runtime::proxy::record_candidate_outcome(raw_msi_url, url, false);
                errors.push(format!("{url}: {err}"));
                continue;
            }
        };
        if !resp.status().is_success() {
            cnx_runtime::proxy::record_candidate_outcome(raw_msi_url, url, false);
            errors.push(format!("{url}: HTTP {}", resp.status()));
            continue;
        }
        if resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"))
        {
            cnx_runtime::proxy::record_candidate_outcome(raw_msi_url, url, false);
            errors.push(format!("{url}: returned text/html instead of binary"));
            continue;
        }

        let staged = match cnx_runtime::proxy::stream_response_to_staged_file(
            resp,
            dest_dir,
            filename,
            min_bytes,
            512 * 1024 * 1024,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => {
                cnx_runtime::proxy::record_candidate_outcome(raw_msi_url, url, false);
                errors.push(format!("{url}: {err}"));
                continue;
            }
        };

        if staged.looks_like_html_file() {
            cnx_runtime::proxy::record_candidate_outcome(raw_msi_url, url, false);
            errors.push(format!("{url}: downloaded HTML error page"));
            continue;
        }
        if let Some(exp) = expected_sha256 {
            if !staged.sha256_hex.eq_ignore_ascii_case(exp) {
                cnx_runtime::proxy::record_candidate_outcome(raw_msi_url, url, false);
                errors.push(format!(
                    "{url}: SHA-256 mismatch (expected {exp}, got {})",
                    staged.sha256_hex
                ));
                continue;
            }
        }

        let verify_tmp = dest_dir.join(format!(".pwsh-verify-{}.part", std::process::id()));
        let _ = tokio::fs::remove_file(&verify_tmp).await;
        staged.commit(&verify_tmp).await?;
        if !has_valid_msi_ole_header(&verify_tmp) {
            let _ = tokio::fs::remove_file(&verify_tmp).await;
            cnx_runtime::proxy::record_candidate_outcome(raw_msi_url, url, false);
            errors.push(format!("{url}: invalid package header signature"));
            continue;
        }

        if cfg!(target_os = "windows") && dest_path.exists() {
            let _ = tokio::fs::remove_file(&dest_path).await;
        }
        tokio::fs::rename(&verify_tmp, &dest_path).await?;
        cnx_runtime::proxy::record_candidate_outcome(raw_msi_url, url, true);
        return Ok(PwshDownloadOutcome {
            installer_path: dest_path,
            version: version.to_string(),
            filename: filename.to_string(),
            used_url: url.clone(),
        });
    }

    anyhow::bail!(
        "经由 gh-proxy 镜像下载 PowerShell {version} ({filename}) 失败（已尝试 {} 个节点）：{}",
        candidates.len(),
        errors.into_iter().take(4).collect::<Vec<_>>().join(" | ")
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum CoreutilsStatus {
    BundledInstalled { bin_dir: PathBuf },
    SystemInstalled { path: PathBuf },
    NotInstalled,
}

impl CoreutilsStatus {
    pub fn status_summary(&self, language: Language) -> String {
        match self {
            Self::BundledInstalled { bin_dir } => match language {
                Language::Chinese => format!(
                    "已随应用默认安装 Coreutils {COREUTILS_VERSION}（{}）",
                    bin_dir.display()
                ),
                Language::English => format!(
                    "Bundled Coreutils {COREUTILS_VERSION} installed ({})",
                    bin_dir.display()
                ),
            },
            Self::SystemInstalled { path } => match language {
                Language::Chinese => format!("已检测到系统级 Coreutils（{}）", path.display()),
                Language::English => {
                    format!("System Coreutils detected ({})", path.display())
                }
            },
            Self::NotInstalled => match language {
                Language::Chinese => {
                    "未检测到 Coreutils；请点击“安装或修复快捷方式”完成默认部署".to_string()
                }
                Language::English => {
                    "Coreutils not installed; click \"Install or repair shortcuts\" to deploy"
                        .to_string()
                }
            },
        }
    }
}

fn dir_has_coreutils_bin(bin_dir: &Path) -> bool {
    if !bin_dir.is_dir() {
        return false;
    }
    if bin_dir.join("coreutils-manager.exe").is_file() {
        return true;
    }
    let has_ls = bin_dir.join("ls.exe").is_file();
    let parent_has_exe = bin_dir
        .parent()
        .is_some_and(|parent| parent.join(COREUTILS_EXE_NAME).is_file());
    has_ls && parent_has_exe
}

/// Pure helper that determines Coreutils installation status given the app install directory,
/// an optional system-wide `coreutils\bin` directory, and an optional `PATH` value.
pub fn detect_coreutils_in_dirs(
    install_dir: &Path,
    system_bin_dir: Option<&Path>,
    path_var: Option<&str>,
) -> CoreutilsStatus {
    let bundled_dir = install_dir.join(COREUTILS_DIR_NAME);
    let bundled_bin = bundled_dir.join(COREUTILS_BIN_DIR);
    if dir_has_coreutils_bin(&bundled_bin) || bundled_dir.join(COREUTILS_EXE_NAME).is_file() {
        return CoreutilsStatus::BundledInstalled {
            bin_dir: bundled_bin,
        };
    }

    if let Some(sys_bin) = system_bin_dir {
        if dir_has_coreutils_bin(sys_bin)
            || sys_bin
                .parent()
                .is_some_and(|parent| parent.join(COREUTILS_EXE_NAME).is_file())
        {
            return CoreutilsStatus::SystemInstalled {
                path: sys_bin.to_path_buf(),
            };
        }
    }

    if let Some(raw_path) = path_var {
        let separator = if cfg!(windows) || raw_path.contains(';') {
            ';'
        } else {
            ':'
        };
        for entry in raw_path
            .split(separator)
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            let dir = Path::new(entry);
            if dir_has_coreutils_bin(dir) {
                return CoreutilsStatus::SystemInstalled {
                    path: dir.to_path_buf(),
                };
            }
        }
    }

    CoreutilsStatus::NotInstalled
}

#[cfg(windows)]
fn system_coreutils_bin_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .map(|root| root.join(COREUTILS_DIR_NAME).join(COREUTILS_BIN_DIR))
}

/// Returns `true` when system-wide Microsoft Coreutils is already installed under `%ProgramFiles%\coreutils`.
#[cfg(windows)]
pub fn is_system_coreutils_installed() -> bool {
    if let Some(bin_dir) = system_coreutils_bin_dir() {
        return dir_has_coreutils_bin(&bin_dir)
            || bin_dir
                .parent()
                .is_some_and(|parent| parent.join(COREUTILS_EXE_NAME).is_file());
    }
    false
}

pub fn detect_coreutils_status(install_dir: &Path) -> CoreutilsStatus {
    #[cfg(windows)]
    {
        let sys_bin = system_coreutils_bin_dir();
        let path_var = std::env::var("PATH").ok();
        detect_coreutils_in_dirs(install_dir, sys_bin.as_deref(), path_var.as_deref())
    }
    #[cfg(not(windows))]
    {
        let _ = install_dir;
        CoreutilsStatus::NotInstalled
    }
}

#[cfg(windows)]
fn probe_powershell_exe(executable: &Path) -> Option<SemVer> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = std::process::Command::new(executable)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$PSVersionTable.PSVersion.ToString()",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_powershell_version(&stdout)
}

pub fn detect_powershell_info() -> PowerShellInfo {
    #[cfg(windows)]
    {
        let mut pwsh_version = probe_powershell_exe(Path::new("pwsh.exe"));
        if pwsh_version.is_none() {
            if let Some(program_files) = std::env::var_os("ProgramFiles") {
                let candidate = PathBuf::from(program_files)
                    .join("PowerShell")
                    .join("7")
                    .join("pwsh.exe");
                if candidate.is_file() {
                    pwsh_version = probe_powershell_exe(&candidate);
                }
            }
        }
        let win_ps_version = if pwsh_version.is_none() {
            probe_powershell_exe(Path::new("powershell.exe"))
        } else {
            None
        };
        PowerShellInfo::classify(pwsh_version, win_ps_version)
    }
    #[cfg(not(windows))]
    {
        PowerShellInfo::not_detected()
    }
}

/// On Windows, prepend the bundled `coreutils\bin` directory to this process's `PATH`
/// so child commands spawned by the app prefer bundled GNU-style utilities.
pub fn prepend_bundled_coreutils_to_process_path() {
    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        if let Ok(current_exe) = std::env::current_exe() {
            if let Some(parent) = current_exe.parent() {
                candidates.push(parent.join(COREUTILS_DIR_NAME).join(COREUTILS_BIN_DIR));
            }
        }
        if let Ok(info) = super::InstallInfo::new() {
            candidates.push(
                info.install_dir
                    .join(COREUTILS_DIR_NAME)
                    .join(COREUTILS_BIN_DIR),
            );
        }

        let Some(bin_dir) = candidates
            .into_iter()
            .find(|dir| dir_has_coreutils_bin(dir))
        else {
            return;
        };

        let current_path = std::env::var_os("PATH").unwrap_or_default();
        let existing: Vec<PathBuf> = std::env::split_paths(&current_path).collect();
        let bin_str = bin_dir.to_string_lossy().into_owned();
        if existing
            .first()
            .is_some_and(|first| first.to_string_lossy().eq_ignore_ascii_case(&bin_str))
        {
            return;
        }
        let mut updated = Vec::with_capacity(existing.len() + 1);
        updated.push(bin_dir);
        for entry in existing {
            if !entry.to_string_lossy().eq_ignore_ascii_case(&bin_str) {
                updated.push(entry);
            }
        }
        if let Ok(joined) = std::env::join_paths(updated) {
            // SAFETY: Called once during single-threaded startup in `main()` before spawning workers.
            unsafe { std::env::set_var("PATH", joined) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_preview_powershell_versions() {
        assert_eq!(
            parse_powershell_version("5.1.22621.4391\r\n"),
            Some(SemVer::new(5, 1, 22621))
        );
        assert_eq!(
            parse_powershell_version("7.4.6"),
            Some(SemVer::new(7, 4, 6))
        );
        assert_eq!(
            parse_powershell_version("7.5.1\n"),
            Some(SemVer::new(7, 5, 1))
        );
        assert_eq!(
            parse_powershell_version("7.6.0-preview.2"),
            Some(SemVer::new(7, 6, 0))
        );
        assert_eq!(parse_powershell_version("8.0"), Some(SemVer::new(8, 0, 0)));
        assert_eq!(parse_powershell_version(""), None);
        assert_eq!(parse_powershell_version("invalid.version"), None);
    }

    #[test]
    fn classifies_powershell_versions_and_upgrade_hints() {
        let legacy = PowerShellInfo::classify(None, Some(SemVer::new(5, 1, 22621)));
        assert_eq!(
            legacy.kind,
            PowerShellStatusKind::LegacyWindowsPowerShellOnly
        );
        assert!(legacy.needs_upgrade_notice());
        assert_eq!(legacy.upgrade_command(), PWSH_WINGET_INSTALL_CMD);
        assert!(legacy
            .banner_message(Language::Chinese)
            .unwrap()
            .contains("5.1.22621"));
        assert!(legacy
            .banner_message(Language::English)
            .unwrap()
            .contains("PowerShell 7"));

        let pwsh_73 = PowerShellInfo::classify(Some(SemVer::new(7, 3, 12)), None);
        assert_eq!(pwsh_73.kind, PowerShellStatusKind::OutdatedPwsh7);
        assert!(pwsh_73.needs_upgrade_notice());
        assert_eq!(pwsh_73.upgrade_command(), PWSH_WINGET_UPGRADE_CMD);
        assert!(pwsh_73
            .banner_message(Language::Chinese)
            .unwrap()
            .contains("7.4+"));

        let pwsh_74 = PowerShellInfo::classify(Some(SemVer::new(7, 4, 6)), None);
        assert_eq!(pwsh_74.kind, PowerShellStatusKind::OutdatedPwsh7);
        assert!(pwsh_74.needs_upgrade_notice());
        assert!(pwsh_74
            .banner_message(Language::English)
            .unwrap()
            .contains("7.6+"));

        let pwsh_76 = PowerShellInfo::classify(Some(SemVer::new(7, 6, 0)), None);
        assert_eq!(pwsh_76.kind, PowerShellStatusKind::UpToDate);
        assert!(!pwsh_76.needs_upgrade_notice());
        assert!(pwsh_76.banner_message(Language::Chinese).is_none());
        assert!(pwsh_76.cli_upgrade_hint().is_none());

        let pwsh_80 = PowerShellInfo::classify(Some(SemVer::new(8, 0, 0)), None);
        assert_eq!(pwsh_80.kind, PowerShellStatusKind::UpToDate);
        assert!(!pwsh_80.needs_upgrade_notice());

        let none = PowerShellInfo::not_detected();
        assert_eq!(none.kind, PowerShellStatusKind::NotDetected);
        assert!(!none.needs_upgrade_notice());
        assert!(none.banner_message(Language::English).is_none());
    }

    #[test]
    fn detects_bundled_system_and_missing_coreutils() {
        let temp = tempfile::tempdir().unwrap();
        let install_dir = temp.path().join("app");
        let system_bin = temp.path().join("ProgramFiles/coreutils/bin");
        std::fs::create_dir_all(&install_dir).unwrap();

        assert_eq!(
            detect_coreutils_in_dirs(&install_dir, Some(&system_bin), None),
            CoreutilsStatus::NotInstalled
        );

        std::fs::create_dir_all(&system_bin).unwrap();
        std::fs::write(system_bin.join("coreutils-manager.exe"), b"mgr").unwrap();
        assert_eq!(
            detect_coreutils_in_dirs(&install_dir, Some(&system_bin), None),
            CoreutilsStatus::SystemInstalled {
                path: system_bin.clone()
            }
        );

        let bundled_bin = install_dir.join(COREUTILS_DIR_NAME).join(COREUTILS_BIN_DIR);
        std::fs::create_dir_all(&bundled_bin).unwrap();
        std::fs::write(
            install_dir
                .join(COREUTILS_DIR_NAME)
                .join(COREUTILS_EXE_NAME),
            b"exe",
        )
        .unwrap();
        std::fs::write(bundled_bin.join("ls.exe"), b"ls").unwrap();
        assert_eq!(
            detect_coreutils_in_dirs(&install_dir, Some(&system_bin), None),
            CoreutilsStatus::BundledInstalled {
                bin_dir: bundled_bin
            }
        );
    }

    #[test]
    fn generates_arch_matched_mirror_urls_with_zero_config_domestic_acceleration() {
        cnx_runtime::proxy::clear_mirror_health_cache();
        assert_eq!(pwsh_windows_arch_slug("x86_64"), "x64");
        assert_eq!(pwsh_windows_arch_slug("aarch64"), "arm64");
        assert_eq!(pwsh_windows_arch_slug("i686"), "x86");

        let default_proxy = cnx_runtime::ProxyConfig::default();
        let fname_x64 = pwsh_msi_filename("7.6.11", "x86_64");
        let mirror_x64 = pwsh_browser_mirror_msi_url("7.6.11", "x86_64", &default_proxy);
        let first_builtin = cnx_runtime::proxy::DEFAULT_GH_PROXY_MIRRORS[0];
        assert!(
            mirror_x64.starts_with(first_builtin),
            "expected built-in mirror prefix, got {mirror_x64}"
        );
        assert!(mirror_x64.ends_with(&fname_x64));

        let custom_proxy = cnx_runtime::ProxyConfig {
            gh_clone_proxy: format!("{first_builtin}custom"),
            ..Default::default()
        };
        let fname_arm64 = pwsh_msi_filename("7.6.11", "aarch64");
        let custom_arm64 = pwsh_browser_mirror_msi_url("v7.6.11", "aarch64", &custom_proxy);
        assert!(custom_arm64.starts_with(&custom_proxy.gh_clone_proxy));
        assert!(custom_arm64.ends_with(&fname_arm64));

        // Domestic-preferred candidates place gh-proxy mirrors ahead of raw direct GitHub
        // even when ProxyConfig is completely empty.
        let raw_asset = pwsh_msi_github_url("7.6.11", "x86_64");
        let domestic_cands = build_pwsh_mirror_candidates(&raw_asset, &default_proxy, true);
        assert!(domestic_cands.len() >= 4);
        assert!(domestic_cands[0].starts_with(first_builtin));
        assert_eq!(
            domestic_cands.last().map(String::as_str),
            Some(raw_asset.as_str())
        );

        let domestic_only = build_pwsh_domestic_only_candidates(&raw_asset, &default_proxy);
        assert!(!domestic_only.is_empty());
        assert!(domestic_only.iter().all(|u| u != &raw_asset));
        assert!(domestic_only[0].starts_with(first_builtin));

        assert_eq!(
            fallback_pinned_pwsh_sha256("7.6.11", "aarch64").as_deref(),
            Some(PWSH_FALLBACK_WIN_ARM64_SHA256)
        );

        let ps_cmd = pwsh_domestic_install_command("7.6.11", "x86_64", &default_proxy);
        assert!(ps_cmd.contains(first_builtin));
        assert!(ps_cmd.contains(&fname_x64));
        assert!(ps_cmd.contains("msiexec.exe"));

        let legacy = PowerShellInfo::classify(None, Some(SemVer::new(5, 1, 22621)));
        let cli_hint = legacy.cli_upgrade_hint().unwrap();
        assert!(cli_hint.contains("国内镜像直链"));
        assert!(cli_hint.contains(first_builtin));
    }

    #[test]
    fn parses_metadata_lts_tags_and_utf16le_bom_checksum_manifests() {
        let meta_arr = r#"{
            "StableReleaseTag": "v7.7.1",
            "LTSReleaseTag": ["v7.4.13", "v7.6.12"]
        }"#;
        assert_eq!(
            parse_pwsh_lts_msi_version_from_metadata(meta_arr).as_deref(),
            Some("7.6.12")
        );

        let stale_meta = r#"{"LTSReleaseTag": ["v7.6.2"]}"#;
        assert_eq!(parse_pwsh_lts_msi_version_from_metadata(stale_meta), None);

        let fname = pwsh_msi_filename("7.6.11", "x86_64");
        let sample_line = format!(
            "{} *{fname}\r\n",
            PWSH_FALLBACK_WIN_X64_SHA256.to_ascii_uppercase()
        );
        let mut utf16le_bytes = vec![0xFF, 0xFE];
        for code_unit in sample_line.encode_utf16() {
            utf16le_bytes.extend_from_slice(&code_unit.to_le_bytes());
        }
        let decoded = decode_checksum_manifest_bytes(&utf16le_bytes);
        assert_eq!(
            lookup_pwsh_sha256(&decoded, &fname).as_deref(),
            Some(PWSH_FALLBACK_WIN_X64_SHA256)
        );
    }

    async fn serve_mock_response_once(
        status: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Option<String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = match tokio::net::TcpListener::bind("127.0.0.1:0").await {
            Ok(l) => l,
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => return None,
            Err(err) => panic!("failed binding loopback listener: {err}"),
        };
        let addr = listener.local_addr().unwrap();
        let status = status.to_string();
        let content_type = content_type.to_string();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut raw = Vec::new();
                let mut buf = [0u8; 1024];
                while let Ok(n) = stream.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if raw.windows(4).any(|w| w == b"\r\n\r\n") || raw.len() >= 16384 {
                        break;
                    }
                }
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            }
        });
        Some(format!("http://{addr}/pkg.bin"))
    }

    #[tokio::test]
    async fn multi_mirror_downloader_skips_html_and_bad_headers_and_verifies_ole_magic() {
        let dir = tempfile::tempdir().unwrap();
        let mut valid_pkg_bytes = MSI_OLE_MAGIC.to_vec();
        valid_pkg_bytes.extend_from_slice(b"mock-ole-compound-package-payload");

        let valid_sample = dir.path().join("valid-header.pkg");
        let invalid_sample = dir.path().join("invalid-header.pkg");
        std::fs::write(&valid_sample, &valid_pkg_bytes).unwrap();
        std::fs::write(&invalid_sample, b"<!DOCTYPE html>not-a-package").unwrap();
        assert!(has_valid_msi_ole_header(&valid_sample));
        assert!(!has_valid_msi_ole_header(&invalid_sample));

        let Some(html_err) =
            serve_mock_response_once("200 OK", "text/html", b"<!DOCTYPE html>blocked".to_vec())
                .await
        else {
            return;
        };
        let bad_magic = serve_mock_response_once(
            "200 OK",
            "application/octet-stream",
            b"NOT_AN_OLE_HEADER_PAYLOAD_12345".to_vec(),
        )
        .await
        .unwrap();
        let good_mirror = serve_mock_response_once(
            "200 OK",
            "application/octet-stream",
            valid_pkg_bytes.clone(),
        )
        .await
        .unwrap();

        let fname = pwsh_msi_filename("7.6.11", "x86_64");
        let outcome = download_pwsh_msi_from_candidates(
            dir.path(),
            "7.6.11",
            &fname,
            &good_mirror,
            &[html_err, bad_magic, good_mirror.clone()],
            None,
            &cnx_runtime::ProxyConfig::default(),
            16,
        )
        .await
        .unwrap();

        assert_eq!(outcome.version, "7.6.11");
        assert_eq!(outcome.used_url, good_mirror);
        assert!(has_valid_msi_ole_header(&outcome.installer_path));
        assert_eq!(
            std::fs::read(&outcome.installer_path).unwrap(),
            valid_pkg_bytes
        );
    }
}
