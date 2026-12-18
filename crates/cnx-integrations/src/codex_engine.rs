//! Official `codex` (`codex app-server`) binary 3-tier discovery and
//! Marketplace + `gh-proxy` multi-mirror one-click installer.
//!
//! Compiled ONLY when `feature = "codex-harness"` is enabled; physically
//! absent from `cnx-only` (Pi-Only) builds.

use anyhow::{bail, Context, Result};
use cnx_providers::codex_config::default_managed_data_dir;
use cnx_providers::proxy::{record_candidate_outcome, stream_response_to_staged_file, ProxyConfig};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::marketplace::{parse_marketplace_repo, MarketplaceSource, DEFAULT_MARKETPLACE_REPO};

pub const CODEX_ENGINE_MARKETPLACE_ID: &str = "codex-engine";
pub const CODEX_ENGINE_RELEASE_TAG: &str = "codex-engine-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexBinarySource {
    EnvOverride,
    Bundled,
    ManagedStore,
    SystemPath,
    /// Bundled lightweight `codex-harness` server shipped inside the installer.
    BundledHarness,
}

impl CodexBinarySource {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::EnvOverride => "环境变量指定",
            Self::Bundled => "随包内置",
            Self::ManagedStore => "插件商店托管",
            Self::SystemPath => "本机系统安装",
            Self::BundledHarness => "随包内置 codex-harness",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::EnvOverride => "Env override",
            Self::Bundled => "Bundled",
            Self::ManagedStore => "Managed store",
            Self::SystemPath => "System PATH",
            Self::BundledHarness => "Bundled codex-harness",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexEngineStatus {
    pub installed: bool,
    pub binary_path: Option<PathBuf>,
    pub source: Option<CodexBinarySource>,
    pub version: Option<String>,
    pub app_server_supported: bool,
}

impl CodexEngineStatus {
    /// Official `codex app-server` binary that the JSON-RPC v2 bridge can spawn.
    /// The bundled lightweight `codex-harness` speaks the same Codex-style
    /// lifecycle over its own notification vocabulary, so it is reported as
    /// installed for offline/intranet use but never routed through the official
    /// app-server bridge.
    pub fn official_app_server_binary(&self) -> Option<&Path> {
        if !self.installed || !self.app_server_supported {
            return None;
        }
        self.binary_path.as_deref()
    }

    pub fn summary_label(&self, chinese: bool) -> String {
        if !self.installed {
            return if chinese {
                "未安装（当前自动回退至内置 Pi 内核）".into()
            } else {
                "Not installed (auto-fallback to built-in Pi runtime)".into()
            };
        }
        let ver = self.version.as_deref().unwrap_or("detected");
        let src = self
            .source
            .map(|s| if chinese { s.label_zh() } else { s.label_en() })
            .unwrap_or(if chinese { "已就绪" } else { "Ready" });
        format!("{ver} ({src})")
    }
}

pub const fn codex_executable_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "codex.exe"
    } else {
        "codex"
    }
}

/// Managed binary installation path: `<managed_data_dir>/bin/codex[.exe]`.
pub fn managed_codex_binary_path() -> Option<PathBuf> {
    default_managed_data_dir().map(|dir| dir.join("bin").join(codex_executable_name()))
}

pub fn bundled_codex_candidates_for_exe(exe_path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let bin_name = codex_executable_name();
    if let Some(exe_dir) = exe_path.parent() {
        out.push(exe_dir.join(bin_name));
        out.push(exe_dir.join("bin").join(bin_name));
        #[cfg(target_os = "macos")]
        if let Some(contents_dir) = exe_dir.parent() {
            let res_dir = contents_dir.join("Resources");
            out.push(res_dir.join("bin").join(bin_name));
            out.push(res_dir.join(bin_name));
        }
    }
    out
}

pub fn system_codex_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let bin_name = codex_executable_name();

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin_name);
            if !out.contains(&candidate) {
                out.push(candidate);
            }
        }
    }

    if let Some(home) = cnx_protocol::paths::user_home_dir() {
        #[cfg(not(target_os = "windows"))]
        {
            for extra in [
                PathBuf::from("/opt/homebrew/bin").join(bin_name),
                PathBuf::from("/usr/local/bin").join(bin_name),
                home.join(".local/bin").join(bin_name),
                home.join(".cargo/bin").join(bin_name),
                home.join(".npm-global/bin").join(bin_name),
            ] {
                if !out.contains(&extra) {
                    out.push(extra);
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
                for arch_triple in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"] {
                    let npm_vendor = appdata
                        .join("npm")
                        .join("node_modules")
                        .join("@openai")
                        .join("codex")
                        .join("vendor")
                        .join(arch_triple)
                        .join("codex")
                        .join("codex.exe");
                    if !out.contains(&npm_vendor) {
                        out.push(npm_vendor);
                    }
                }
            }
            if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
                let prog = local_appdata
                    .join("Programs")
                    .join("codex")
                    .join("codex.exe");
                if !out.contains(&prog) {
                    out.push(prog);
                }
            }
            let cargo_bin = home.join(".cargo").join("bin").join("codex.exe");
            if !out.contains(&cargo_bin) {
                out.push(cargo_bin);
            }
        }
    }

    out
}

fn run_silent_probe(path: &Path, args: &[&str], timeout: Duration) -> Option<(bool, String)> {
    if !path.is_file() {
        return None;
    }
    let mut cmd = Command::new(path);
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().ok()?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let reader_handle = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(ref mut s) = stdout_pipe {
            let _ = s.take(4096).read_to_end(&mut out);
        }
        if out.is_empty() {
            if let Some(ref mut e) = stderr_pipe {
                let _ = e.take(4096).read_to_end(&mut out);
            }
        }
        String::from_utf8_lossy(&out).trim().to_string()
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = reader_handle.join().unwrap_or_default();
                return Some((status.success(), text));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                return None;
            }
        }
    }
}

pub fn probe_codex_binary(path: &Path, source: CodexBinarySource) -> Option<CodexEngineStatus> {
    let (ver_ok, ver_out) = run_silent_probe(path, &["--version"], Duration::from_secs(3))?;
    if !ver_ok {
        return None;
    }
    let version = ver_out
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let (app_ok, _) = run_silent_probe(path, &["app-server", "--help"], Duration::from_secs(3))
        .unwrap_or((false, String::new()));
    if !app_ok {
        return None;
    }

    Some(CodexEngineStatus {
        installed: true,
        binary_path: Some(path.to_path_buf()),
        source: Some(source),
        version,
        app_server_supported: true,
    })
}

/// Probes the 3-tier binary discovery hierarchy:
/// 0. Explicit `CODEX_NATIVE_CODEX_BIN` environment override (if set)
/// 1. Bundled alongside application executable
/// 2. Managed store `<managed_data_dir>/bin/codex[.exe]`
/// 3. System `PATH` & common installation directories
pub fn detect_codex_engine() -> CodexEngineStatus {
    let env_override = std::env::var_os("CODEX_NATIVE_CODEX_BIN").map(PathBuf::from);
    let current_exe = std::env::current_exe().ok();
    let bundled = current_exe
        .as_deref()
        .map(bundled_codex_candidates_for_exe)
        .unwrap_or_default();
    let managed = managed_codex_binary_path();
    let system = system_codex_candidates();
    let status = detect_codex_engine_from_tiers(
        env_override.as_deref(),
        &bundled,
        managed.as_deref(),
        &system,
    );
    if status.installed {
        return status;
    }
    // Release packages ship `codex-harness.zst`; when no official `codex`
    // binary is present, use that bundled harness instead of downloading the
    // official engine from the network (required for intranet deployments).
    current_exe
        .as_deref()
        .and_then(|exe| {
            bundled_harness_engine_status(
                exe,
                crate::bundled_harness::managed_harness_binary_path().as_deref(),
            )
        })
        .unwrap_or(status)
}

/// Reports the bundled `codex-harness` payload as an installed local engine.
///
/// The managed binary may belong to a different installation. Only this
/// executable's archive establishes that the current build ships the harness.
fn bundled_harness_engine_status(exe: &Path, managed: Option<&Path>) -> Option<CodexEngineStatus> {
    let archive = crate::bundled_harness::bundled_harness_archive_path_for_exe(exe)?;
    let path = managed.filter(|p| p.is_file()).unwrap_or(&archive);
    Some(CodexEngineStatus {
        installed: true,
        binary_path: Some(path.to_path_buf()),
        source: Some(CodexBinarySource::BundledHarness),
        version: Some(format!("codex-harness {}", env!("CARGO_PKG_VERSION"))),
        // The bundled harness does not implement the official `codex app-server`
        // wire notifications, so turns keep using the built-in Pi runtime.
        app_server_supported: false,
    })
}

pub fn detect_codex_engine_from_tiers(
    env_override: Option<&Path>,
    bundled_candidates: &[PathBuf],
    managed_candidate: Option<&Path>,
    system_candidates: &[PathBuf],
) -> CodexEngineStatus {
    if let Some(p) = env_override {
        if let Some(st) = probe_codex_binary(p, CodexBinarySource::EnvOverride) {
            return st;
        }
    }
    for p in bundled_candidates {
        if let Some(st) = probe_codex_binary(p, CodexBinarySource::Bundled) {
            return st;
        }
    }
    if let Some(p) = managed_candidate {
        if let Some(st) = probe_codex_binary(p, CodexBinarySource::ManagedStore) {
            return st;
        }
    }
    for p in system_candidates {
        if let Some(st) = probe_codex_binary(p, CodexBinarySource::SystemPath) {
            return st;
        }
    }
    CodexEngineStatus::default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodexPlatformAssetSpec {
    pub marketplace_tar_asset: &'static str,
    pub marketplace_raw_asset: &'static str,
    pub upstream_tar_asset: &'static str,
}

pub fn current_codex_platform_asset() -> Result<CodexPlatformAssetSpec> {
    codex_platform_asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

pub fn codex_platform_asset_for(os: &str, arch: &str) -> Result<CodexPlatformAssetSpec> {
    match (os, arch) {
        ("macos", "aarch64") => Ok(CodexPlatformAssetSpec {
            marketplace_tar_asset: "codex-aarch64-apple-darwin.tar.gz",
            marketplace_raw_asset: "codex-macos-arm64",
            upstream_tar_asset: "codex-aarch64-apple-darwin.tar.gz",
        }),
        ("macos", "x86_64") => Ok(CodexPlatformAssetSpec {
            marketplace_tar_asset: "codex-x86_64-apple-darwin.tar.gz",
            marketplace_raw_asset: "codex-macos-x64",
            upstream_tar_asset: "codex-x86_64-apple-darwin.tar.gz",
        }),
        ("windows", "x86_64") => Ok(CodexPlatformAssetSpec {
            marketplace_tar_asset: "codex-x86_64-pc-windows-msvc.exe.tar.gz",
            marketplace_raw_asset: "codex-windows-x64.exe",
            upstream_tar_asset: "codex-x86_64-pc-windows-msvc.exe.tar.gz",
        }),
        ("windows", "aarch64") => Ok(CodexPlatformAssetSpec {
            marketplace_tar_asset: "codex-aarch64-pc-windows-msvc.exe.tar.gz",
            marketplace_raw_asset: "codex-windows-arm64.exe",
            upstream_tar_asset: "codex-aarch64-pc-windows-msvc.exe.tar.gz",
        }),
        ("linux", "x86_64") => Ok(CodexPlatformAssetSpec {
            marketplace_tar_asset: "codex-x86_64-unknown-linux-musl.tar.gz",
            marketplace_raw_asset: "codex-linux-x64",
            upstream_tar_asset: "codex-x86_64-unknown-linux-musl.tar.gz",
        }),
        ("linux", "aarch64") => Ok(CodexPlatformAssetSpec {
            marketplace_tar_asset: "codex-aarch64-unknown-linux-musl.tar.gz",
            marketplace_raw_asset: "codex-linux-arm64",
            upstream_tar_asset: "codex-aarch64-unknown-linux-musl.tar.gz",
        }),
        _ => bail!(
            "Official codex prebuilt binary is unavailable for platform {os}/{arch}; switch to built-in Pi native engine"
        ),
    }
}

/// Parses standard `SHA256SUMS` lines (`<64-hex>  <filename>` or `<64-hex> *<filename>`).
pub fn lookup_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        let base_name = name.rsplit('/').next().unwrap_or(name);
        if hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && base_name == asset_name
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn parse_tar_octal(field: &[u8]) -> Result<u64> {
    // Handle GNU base-256 binary length extension if high bit is set.
    if field.first().is_some_and(|b| (*b & 0x80) != 0) {
        let mut val: u64 = 0;
        for &b in &field[1..] {
            val = val
                .checked_shl(8)
                .and_then(|v| v.checked_add(u64::from(b)))
                .context("TAR binary size overflow")?;
        }
        return Ok(val);
    }
    let text = std::str::from_utf8(field)
        .unwrap_or("")
        .trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).with_context(|| format!("Invalid TAR octal size '{text}'"))
}

fn is_codex_executable_entry_name(entry_path: &str, windows_target: bool) -> bool {
    let clean = entry_path.trim().trim_matches('\0').replace('\\', "/");
    let base = clean.rsplit('/').next().unwrap_or(&clean);
    if base.is_empty() || base.starts_with('.') {
        return false;
    }
    let lower = base.to_ascii_lowercase();
    for bad_ext in [
        ".sha256", ".sig", ".pem", ".txt", ".md", ".json", ".toml", ".tar", ".gz", ".zip",
    ] {
        if lower.ends_with(bad_ext) {
            return false;
        }
    }
    if windows_target {
        lower.starts_with("codex") && lower.ends_with(".exe")
    } else {
        lower == "codex" || lower.starts_with("codex-")
    }
}

/// Pure-Rust `.tar.gz` extractor for single-binary `codex` release archives.
pub fn extract_codex_binary_from_tar_gz(
    archive_path: &Path,
    dest_file: &Path,
    windows_target: bool,
    min_bytes: u64,
) -> Result<String> {
    const MAX_BINARY_BYTES: u64 = 256 * 1024 * 1024;
    let file = fs::File::open(archive_path)
        .with_context(|| format!("Failed to open archive {}", archive_path.display()))?;
    let mut gz = GzDecoder::new(file);
    let mut header = [0u8; 512];
    let mut pending_long_name: Option<String> = None;

    loop {
        let mut read_hdr = 0usize;
        while read_hdr < 512 {
            let n = gz.read(&mut header[read_hdr..])?;
            if n == 0 {
                break;
            }
            read_hdr += n;
        }
        if read_hdr == 0 {
            break;
        }
        if read_hdr < 512 {
            bail!("Truncated TAR header in {}", archive_path.display());
        }
        if header.iter().all(|&b| b == 0) {
            break;
        }

        let size = parse_tar_octal(&header[124..136])?;
        let typeflag = header[156];

        let raw_name = {
            let name_end = header[0..100].iter().position(|&b| b == 0).unwrap_or(100);
            let name_part = String::from_utf8_lossy(&header[0..name_end]);
            let prefix_end = header[345..500].iter().position(|&b| b == 0).unwrap_or(155);
            let prefix_part = String::from_utf8_lossy(&header[345..345 + prefix_end]);
            if prefix_part.is_empty() {
                name_part.into_owned()
            } else {
                format!("{prefix_part}/{name_part}")
            }
        };
        let effective_name = pending_long_name.take().unwrap_or(raw_name);

        if typeflag == b'L' && size <= 4096 {
            let mut name_buf = vec![0u8; size as usize];
            gz.read_exact(&mut name_buf)?;
            let pad = ((512 - (size % 512)) % 512) as usize;
            if pad > 0 {
                let mut skip = [0u8; 512];
                gz.read_exact(&mut skip[..pad])?;
            }
            pending_long_name = Some(
                String::from_utf8_lossy(&name_buf)
                    .trim_matches('\0')
                    .to_string(),
            );
            continue;
        }

        let is_regular_file = typeflag == b'0' || typeflag == 0;
        if is_regular_file && is_codex_executable_entry_name(&effective_name, windows_target) {
            if size < min_bytes {
                bail!(
                    "Extracted codex binary '{}' is unexpectedly small ({size} bytes < {min_bytes})",
                    effective_name
                );
            }
            if size > MAX_BINARY_BYTES {
                bail!(
                    "Extracted codex binary '{}' exceeds 256 MiB safety limit ({size} bytes)",
                    effective_name
                );
            }
            if let Some(parent) = dest_file.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = fs::File::create(dest_file)?;
            let mut hasher = Sha256::new();
            let mut remaining = size;
            let mut buf = [0u8; 32 * 1024];
            while remaining > 0 {
                let to_read = (remaining as usize).min(buf.len());
                let n = gz.read(&mut buf[..to_read])?;
                if n == 0 {
                    bail!("Unexpected EOF while extracting codex binary from TAR.GZ");
                }
                out.write_all(&buf[..n])?;
                hasher.update(&buf[..n]);
                remaining -= n as u64;
            }
            out.sync_all()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(dest_file, fs::Permissions::from_mode(0o755))?;
            }
            let digest = hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            return Ok(digest);
        }

        // Skip non-matching entry payload + 512-byte block padding.
        let padded = size.div_ceil(512) * 512;
        std::io::copy(&mut (&mut gz).take(padded), &mut std::io::sink())?;
    }

    bail!(
        "Archive {} did not contain a valid codex executable",
        archive_path.display()
    )
}

#[derive(Debug, Clone)]
struct DownloadSourceSpec {
    raw_github_url: String,
    sums_github_url: Option<String>,
    asset_name: String,
    is_tar_gz: bool,
}

fn build_codex_download_sources(
    marketplace_repo: &str,
    spec: CodexPlatformAssetSpec,
) -> Vec<DownloadSourceSpec> {
    let (owner, repo) = match parse_marketplace_repo(marketplace_repo) {
        Ok(MarketplaceSource::GitHubRepo { owner, repo, .. }) => (owner, repo),
        _ => (
            "vibeunion".to_string(),
            "codex-native-marketplace".to_string(),
        ),
    };
    let market_base =
        format!("https://github.com/{owner}/{repo}/releases/download/{CODEX_ENGINE_RELEASE_TAG}");
    let sums_url = format!("{market_base}/SHA256SUMS");

    let mut sources = vec![
        DownloadSourceSpec {
            raw_github_url: format!("{market_base}/{}", spec.marketplace_tar_asset),
            sums_github_url: Some(sums_url.clone()),
            asset_name: spec.marketplace_tar_asset.to_string(),
            is_tar_gz: true,
        },
        DownloadSourceSpec {
            raw_github_url: format!("{market_base}/{}", spec.marketplace_raw_asset),
            sums_github_url: Some(sums_url),
            asset_name: spec.marketplace_raw_asset.to_string(),
            is_tar_gz: false,
        },
        DownloadSourceSpec {
            raw_github_url: format!(
                "https://github.com/openai/codex/releases/latest/download/{}",
                spec.upstream_tar_asset
            ),
            sums_github_url: None,
            asset_name: spec.upstream_tar_asset.to_string(),
            is_tar_gz: true,
        },
    ];
    if owner != "vibeunion" || repo != "codex-native-marketplace" {
        let default_base = format!(
            "https://github.com/{DEFAULT_MARKETPLACE_REPO}/releases/download/{CODEX_ENGINE_RELEASE_TAG}"
        );
        sources.insert(
            2,
            DownloadSourceSpec {
                raw_github_url: format!("{default_base}/{}", spec.marketplace_tar_asset),
                sums_github_url: Some(format!("{default_base}/SHA256SUMS")),
                asset_name: spec.marketplace_tar_asset.to_string(),
                is_tar_gz: true,
            },
        );
    }
    sources
}

async fn fetch_optional_sha256(
    client: &reqwest::Client,
    sums_github_url: &str,
    asset_name: &str,
    proxy: &ProxyConfig,
) -> Option<String> {
    let candidates = proxy.github_url_candidates_prioritized(sums_github_url);
    for url in &candidates {
        let Ok(resp) = client.get(url).send().await else {
            record_candidate_outcome(sums_github_url, url, false);
            continue;
        };
        if !resp.status().is_success() {
            record_candidate_outcome(sums_github_url, url, false);
            continue;
        }
        let body = cnx_providers::proxy::read_response_text_bounded(resp, 512 * 1024)
            .await
            .unwrap_or_default();
        if let Some(sha) = lookup_sha256_for_asset(&body, asset_name) {
            record_candidate_outcome(sums_github_url, url, true);
            return Some(sha);
        }
    }
    None
}

/// Downloads, SHA-256 verifies (when hosted with `SHA256SUMS`), extracts, and executable-probes
/// the official `codex` binary into `<managed_data_dir>/bin/codex[.exe]`, automatically enabling
/// built-in `gh-proxy` mirror fallback for fast domestic connectivity.
pub async fn install_managed_codex_engine(
    marketplace_repo: &str,
    proxy: &ProxyConfig,
) -> Result<CodexEngineStatus> {
    let dest_path = managed_codex_binary_path()
        .context("Cannot resolve managed data directory (~/.codex-native/bin)")?;
    let bin_dir = dest_path
        .parent()
        .context("Invalid managed codex binary directory")?
        .to_path_buf();
    tokio::fs::create_dir_all(&bin_dir).await?;

    let platform_spec = current_codex_platform_asset()?;
    let mut effective_proxy = proxy.clone();
    // Always enable gh-proxy multi-mirror fallback for one-click kernel downloads
    // so users without a VPN get automatic domestic mirror acceleration.
    effective_proxy.enable_builtin_gh_mirrors = true;

    let client = effective_proxy.build_reqwest_client_with_connect_timeout(180, 8)?;
    let sources = build_codex_download_sources(marketplace_repo, platform_spec);
    let mut errors = Vec::new();

    for source in &sources {
        let expected_sha = match source.sums_github_url.as_deref() {
            Some(sums_url) => {
                fetch_optional_sha256(&client, sums_url, &source.asset_name, &effective_proxy).await
            }
            None => None,
        };
        let candidates = effective_proxy.github_url_candidates_prioritized(&source.raw_github_url);

        for url in &candidates {
            let resp = match client.get(url).send().await {
                Ok(r) => r,
                Err(err) => {
                    record_candidate_outcome(&source.raw_github_url, url, false);
                    errors.push(format!("{url}: {err}"));
                    continue;
                }
            };
            if !resp.status().is_success() {
                record_candidate_outcome(&source.raw_github_url, url, false);
                errors.push(format!("{url}: HTTP {}", resp.status()));
                continue;
            }
            if resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"))
            {
                record_candidate_outcome(&source.raw_github_url, url, false);
                errors.push(format!("{url}: returned text/html instead of binary"));
                continue;
            }

            let staged = match stream_response_to_staged_file(
                resp,
                &bin_dir,
                &source.asset_name,
                64 * 1024,
                256 * 1024 * 1024,
            )
            .await
            {
                Ok(s) => s,
                Err(err) => {
                    record_candidate_outcome(&source.raw_github_url, url, false);
                    errors.push(format!("{url}: {err}"));
                    continue;
                }
            };

            if staged.looks_like_html_file() {
                record_candidate_outcome(&source.raw_github_url, url, false);
                errors.push(format!("{url}: downloaded HTML error page"));
                continue;
            }
            if let Some(ref exp) = expected_sha {
                if !staged.sha256_hex.eq_ignore_ascii_case(exp) {
                    record_candidate_outcome(&source.raw_github_url, url, false);
                    errors.push(format!(
                        "{url}: SHA-256 mismatch (expected {exp}, got {})",
                        staged.sha256_hex
                    ));
                    continue;
                }
            }

            let verify_tmp = bin_dir.join(format!(
                ".codex-verify-{}.{}",
                std::process::id(),
                if cfg!(target_os = "windows") {
                    "exe"
                } else {
                    "bin"
                }
            ));
            let _ = tokio::fs::remove_file(&verify_tmp).await;

            if source.is_tar_gz {
                let archive_tmp =
                    bin_dir.join(format!(".codex-archive-{}.tar.gz", std::process::id()));
                staged.commit(&archive_tmp).await?;
                let archive_clone = archive_tmp.clone();
                let verify_clone = verify_tmp.clone();
                let extract_res = tokio::task::spawn_blocking(move || {
                    let res = extract_codex_binary_from_tar_gz(
                        &archive_clone,
                        &verify_clone,
                        cfg!(target_os = "windows"),
                        64 * 1024,
                    );
                    let _ = fs::remove_file(&archive_clone);
                    res
                })
                .await
                .context("Archive extraction join failed")?;

                if let Err(err) = extract_res {
                    let _ = tokio::fs::remove_file(&verify_tmp).await;
                    record_candidate_outcome(&source.raw_github_url, url, false);
                    errors.push(format!("{url}: {err}"));
                    continue;
                }
            } else {
                staged.commit(&verify_tmp).await?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let _ = fs::set_permissions(&verify_tmp, fs::Permissions::from_mode(0o755));
                }
            }

            // Probe `--version` and `app-server --help` BEFORE replacing target binary!
            let verify_for_probe = verify_tmp.clone();
            let probed = tokio::task::spawn_blocking(move || {
                probe_codex_binary(&verify_for_probe, CodexBinarySource::ManagedStore)
            })
            .await
            .ok()
            .flatten();

            let Some(mut status) = probed else {
                let _ = tokio::fs::remove_file(&verify_tmp).await;
                record_candidate_outcome(&source.raw_github_url, url, false);
                errors.push(format!(
                    "{url}: downloaded binary failed `codex app-server --help` verification"
                ));
                continue;
            };

            if cfg!(target_os = "windows") && dest_path.exists() {
                let _ = tokio::fs::remove_file(&dest_path).await;
            }
            tokio::fs::rename(&verify_tmp, &dest_path)
                .await
                .with_context(|| {
                    format!("Failed to finalize codex binary at {}", dest_path.display())
                })?;
            record_candidate_outcome(&source.raw_github_url, url, true);
            status.binary_path = Some(dest_path);
            return Ok(status);
        }
    }

    bail!(
        "Failed to download official Codex engine via Marketplace / gh-proxy ({} attempts): {}",
        errors.len(),
        errors.into_iter().take(5).collect::<Vec<_>>().join(" | ")
    )
}

/// Removes the managed `<managed_data_dir>/bin/codex[.exe]` binary if installed.
pub fn uninstall_managed_codex_engine() -> Result<bool> {
    let Some(path) = managed_codex_binary_path() else {
        return Ok(false);
    };
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_file(&path).with_context(|| format!("Failed to remove {}", path.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;

    fn build_single_file_tar_gz(entry_name: &str, payload: &[u8]) -> Vec<u8> {
        let mut tar = Vec::new();
        let mut header = [0u8; 512];
        let name_bytes = entry_name.as_bytes();
        header[..name_bytes.len()].copy_from_slice(name_bytes);
        // mode 0755
        header[100..107].copy_from_slice(b"0000755");
        header[108..115].copy_from_slice(b"0000000");
        header[116..123].copy_from_slice(b"0000000");
        let size_octal = format!("{:011o}", payload.len());
        header[124..135].copy_from_slice(size_octal.as_bytes());
        header[136..147].copy_from_slice(b"14700000000");
        // checksum placeholder (8 spaces)
        header[148..156].fill(b' ');
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u32 = header.iter().map(|&b| u32::from(b)).sum();
        let chk_str = format!("{checksum:06o}\0 ");
        header[148..156].copy_from_slice(chk_str.as_bytes());

        tar.extend_from_slice(&header);
        tar.extend_from_slice(payload);
        let pad = (512 - (payload.len() % 512)) % 512;
        tar.resize(tar.len() + pad + 1024, 0);

        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&tar).unwrap();
        enc.finish().unwrap()
    }

    #[test]
    fn extracts_codex_from_tar_gz_and_parses_sha256sums() {
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("codex-test.tar.gz");
        let payload = b"#!/bin/sh\necho codex-cli 0.118.0\n";
        let gz_bytes = build_single_file_tar_gz("codex-aarch64-apple-darwin", payload);
        fs::write(&archive_path, &gz_bytes).unwrap();

        let out_bin = dir.path().join("bin").join("codex");
        let sha = extract_codex_binary_from_tar_gz(&archive_path, &out_bin, false, 8).unwrap();
        assert_eq!(fs::read(&out_bin).unwrap(), payload);
        assert_eq!(sha.len(), 64);

        let sums = format!(
            "# comment\n{sha}  codex-aarch64-apple-darwin.tar.gz\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *codex-windows-x64.exe\n"
        );
        assert_eq!(
            lookup_sha256_for_asset(&sums, "codex-aarch64-apple-darwin.tar.gz").as_deref(),
            Some(sha.as_str())
        );
        assert_eq!(
            lookup_sha256_for_asset(&sums, "codex-windows-x64.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert!(lookup_sha256_for_asset(&sums, "missing.tar.gz").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn three_tier_discovery_prefers_bundled_then_managed_then_system_and_checks_app_server() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let write_mock = |path: &Path, ver: &str, supports_app_server: bool| {
            let script = if supports_app_server {
                format!(
                    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"{ver}\"; exit 0; fi\nif [ \"$1\" = \"app-server\" ]; then echo \"usage: codex app-server\"; exit 0; fi\nexit 1\n"
                )
            } else {
                format!(
                    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"{ver}\"; exit 0; fi\nexit 2\n"
                )
            };
            fs::write(path, script).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };

        let bundled_bad = dir.path().join("bundled_old_codex");
        let managed_good = dir.path().join("managed_codex");
        let system_good = dir.path().join("system_codex");
        write_mock(&bundled_bad, "codex 0.1.0-legacy", false);
        write_mock(&managed_good, "codex-cli 0.118.0", true);
        write_mock(&system_good, "codex-cli 0.115.0", true);

        // Bundled lacks `app-server`, so discovery skips it and selects ManagedStore over SystemPath!
        let st = detect_codex_engine_from_tiers(
            None,
            std::slice::from_ref(&bundled_bad),
            Some(&managed_good),
            std::slice::from_ref(&system_good),
        );
        assert!(st.installed);
        assert!(st.app_server_supported);
        assert_eq!(st.source, Some(CodexBinarySource::ManagedStore));
        assert_eq!(st.version.as_deref(), Some("codex-cli 0.118.0"));
        assert_eq!(st.binary_path.as_deref(), Some(managed_good.as_path()));

        // When bundled binary supports `app-server`, Tier 1 wins!
        let bundled_good = dir.path().join("bundled_codex");
        write_mock(&bundled_good, "codex-cli 0.120.0-bundled", true);
        let st_bundled = detect_codex_engine_from_tiers(
            None,
            std::slice::from_ref(&bundled_good),
            Some(&managed_good),
            &[system_good],
        );
        assert_eq!(st_bundled.source, Some(CodexBinarySource::Bundled));
        assert_eq!(
            st_bundled.version.as_deref(),
            Some("codex-cli 0.120.0-bundled")
        );
    }

    #[test]
    fn bundled_harness_is_reported_as_installed_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("app");
        let binary = dir.path().join("codex-harness");
        fs::write(&binary, b"harness").unwrap();
        assert!(bundled_harness_engine_status(&exe, Some(&binary)).is_none());

        let archive = dir
            .path()
            .join(crate::bundled_harness::BUNDLED_HARNESS_ARCHIVE_NAME);
        fs::write(&archive, b"archive").unwrap();
        let pending = bundled_harness_engine_status(&exe, None).unwrap();
        assert_eq!(pending.binary_path.as_deref(), Some(archive.as_path()));
        assert!(pending.official_app_server_binary().is_none());
        let st = bundled_harness_engine_status(&exe, Some(&binary)).unwrap();
        assert!(st.installed);
        assert_eq!(st.source, Some(CodexBinarySource::BundledHarness));
        assert_eq!(st.binary_path.as_deref(), Some(binary.as_path()));
        assert!(st.version.as_deref().unwrap().starts_with("codex-harness "));
        // Not the official app-server protocol: the desktop bridge must keep
        // running turns on the built-in runtime instead of spawning it.
        assert!(!st.app_server_supported);
        assert!(st.official_app_server_binary().is_none());
    }

    #[test]
    fn platform_asset_matrix_covers_supported_desktop_targets() {
        for (os, arch) in [
            ("macos", "aarch64"),
            ("macos", "x86_64"),
            ("windows", "x86_64"),
            ("windows", "aarch64"),
            ("linux", "x86_64"),
            ("linux", "aarch64"),
        ] {
            let spec = codex_platform_asset_for(os, arch).unwrap();
            assert!(spec.upstream_tar_asset.ends_with(".tar.gz"));
        }
        // LoongArch64 / RISC-V Linux machines cleanly report no upstream proprietary/OpenAI prebuilt binary.
        assert!(codex_platform_asset_for("linux", "loongarch64").is_err());
    }
}
