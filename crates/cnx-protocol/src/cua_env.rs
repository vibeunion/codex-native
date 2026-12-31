use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CUA_DOCS_URL: &str = concat!("https", "://", "cua.ai/docs/cua-driver/guides/gemini");
const INSTALLED_CACHE_TTL: Duration = Duration::from_secs(15);
const NOT_INSTALLED_CACHE_TTL: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostCuaDriverStatus {
    Installed {
        binary_path: PathBuf,
        version: String,
    },
    NotInstalled,
}

impl HostCuaDriverStatus {
    pub fn is_installed(&self) -> bool {
        matches!(self, Self::Installed { .. })
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Installed { version, .. } => Some(version.as_str()),
            Self::NotInstalled => None,
        }
    }

    pub fn binary_path(&self) -> Option<&Path> {
        match self {
            Self::Installed { binary_path, .. } => Some(binary_path.as_path()),
            Self::NotInstalled => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CuaDiscoveryEnvRoots {
    pub home_dir: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub program_files: Option<PathBuf>,
    pub cargo_home: Option<PathBuf>,
}

impl CuaDiscoveryEnvRoots {
    pub fn from_env() -> Self {
        Self {
            home_dir: std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            local_app_data: std::env::var_os("LOCALAPPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            program_files: std::env::var_os("ProgramFiles")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            cargo_home: std::env::var_os("CARGO_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        }
    }
}

pub fn cua_driver_executable_name_for_os(is_windows: bool) -> &'static str {
    if is_windows {
        "cua-driver.exe"
    } else {
        "cua-driver"
    }
}

pub fn dir_has_cua_driver_binary_for_os(dir: &Path, is_windows: bool) -> bool {
    dir.join(cua_driver_executable_name_for_os(is_windows))
        .is_file()
}

pub fn discover_cua_driver_dirs_from_roots(
    exe_dir: Option<&Path>,
    roots: &CuaDiscoveryEnvRoots,
    is_windows: bool,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(dir) = exe_dir {
        candidates.push(dir.to_path_buf());
        candidates.push(dir.join("bin"));
        if dir.file_name().is_some_and(|n| n == "deps") {
            if let Some(parent) = dir.parent() {
                candidates.push(parent.to_path_buf());
                candidates.push(parent.join("bin"));
            }
        }
    }

    if let Some(home) = &roots.home_dir {
        candidates.push(home.join(".local").join("bin"));
        candidates.push(home.join(".cua").join("bin"));
        candidates.push(home.join(".codex-native").join("bin"));
        candidates.push(home.join(".cargo").join("bin"));
        if !is_windows {
            candidates.push(
                home.join("Applications")
                    .join("CuaDriver.app")
                    .join("Contents")
                    .join("MacOS"),
            );
            candidates.push(
                home.join("Applications")
                    .join("Cua Spaces.app")
                    .join("Contents")
                    .join("MacOS"),
            );
        }
    }

    if let Some(cargo_home) = &roots.cargo_home {
        candidates.push(cargo_home.join("bin"));
    }

    if is_windows {
        if let Some(lad) = &roots.local_app_data {
            candidates.push(lad.join("cua-driver").join("bin"));
            candidates.push(lad.join("cua-driver"));
            candidates.push(lad.join("Cua").join("bin"));
            candidates.push(lad.join("Programs").join("CuaDriver").join("bin"));
            candidates.push(lad.join("Programs").join("CuaDriver"));
            candidates.push(lad.join("Microsoft").join("WinGet").join("Links"));
        }
        if let Some(pf) = &roots.program_files {
            candidates.push(pf.join("CuaDriver").join("bin"));
            candidates.push(pf.join("CuaDriver"));
        }
    } else {
        for fixed in [
            "/Applications/CuaDriver.app/Contents/MacOS",
            "/Applications/Cua Spaces.app/Contents/MacOS",
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/snap/bin",
        ] {
            candidates.push(PathBuf::from(fixed));
        }
    }

    let mut deduped = Vec::new();
    for dir in candidates {
        let dup = deduped.iter().any(|existing: &PathBuf| {
            if is_windows {
                existing
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&dir.to_string_lossy())
            } else {
                existing == &dir
            }
        });
        if !dup {
            deduped.push(dir);
        }
    }
    deduped
}

pub fn find_cua_driver_dir_in_path_os(current_path: &OsStr, is_windows: bool) -> Option<PathBuf> {
    std::env::split_paths(current_path).find(|dir| {
        !dir.as_os_str().is_empty() && dir_has_cua_driver_binary_for_os(dir, is_windows)
    })
}

pub fn append_discovered_cua_driver_dir_to_path_entries(
    candidates: &[PathBuf],
    current_path: &OsStr,
    is_windows: bool,
) -> Option<(PathBuf, OsString)> {
    if let Some(existing_dir) = find_cua_driver_dir_in_path_os(current_path, is_windows) {
        return Some((existing_dir, current_path.to_os_string()));
    }
    let found_dir = candidates
        .iter()
        .find(|dir| dir_has_cua_driver_binary_for_os(dir, is_windows))?
        .clone();
    let mut entries: Vec<PathBuf> = std::env::split_paths(current_path)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    entries.push(found_dir.clone());
    let joined = std::env::join_paths(entries).ok()?;
    Some((found_dir, joined))
}

static CUA_PATH_UPDATE_LOCK: Mutex<()> = Mutex::new(());

pub fn ensure_host_cua_driver_in_process_path() -> Option<PathBuf> {
    let _guard = CUA_PATH_UPDATE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let current_path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(existing) = find_cua_driver_dir_in_path_os(&current_path, cfg!(windows)) {
        return Some(existing);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let roots = CuaDiscoveryEnvRoots::from_env();
    let candidates = discover_cua_driver_dirs_from_roots(exe_dir.as_deref(), &roots, cfg!(windows));
    let (found_dir, joined) = append_discovered_cua_driver_dir_to_path_entries(
        &candidates,
        &current_path,
        cfg!(windows),
    )?;
    if joined != current_path {
        // SAFETY: Serialized by CUA_PATH_UPDATE_LOCK across the process.
        unsafe { std::env::set_var("PATH", joined) };
        invalidate_host_cua_driver_status_cache();
    }
    Some(found_dir)
}

pub fn resolve_cua_driver_binary_path() -> Option<PathBuf> {
    let dir = ensure_host_cua_driver_in_process_path()?;
    let bin = dir.join(cua_driver_executable_name_for_os(cfg!(windows)));
    bin.is_file().then_some(bin)
}

struct CachedCuaProbe {
    checked_at: Instant,
    status: HostCuaDriverStatus,
}

fn cua_probe_cache() -> &'static Mutex<Option<CachedCuaProbe>> {
    static CACHE: OnceLock<Mutex<Option<CachedCuaProbe>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub fn invalidate_host_cua_driver_status_cache() {
    let mut slot = cua_probe_cache().lock().unwrap_or_else(|e| e.into_inner());
    *slot = None;
}

fn run_cua_version_probe(cua_bin: &Path) -> Option<String> {
    let mut cmd = Command::new(cua_bin);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut buf = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut buf);
                }
                if buf.trim().is_empty() {
                    if let Some(mut err) = child.stderr.take() {
                        let _ = err.read_to_string(&mut buf);
                    }
                }
                let line = buf.lines().next().unwrap_or("").trim().to_string();
                return (!line.is_empty()).then_some(line);
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => return None,
        }
    }
}

pub fn probe_host_cua_driver_status() -> HostCuaDriverStatus {
    {
        let slot = cua_probe_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = slot.as_ref() {
            let ttl = if entry.status.is_installed() {
                INSTALLED_CACHE_TTL
            } else {
                NOT_INSTALLED_CACHE_TTL
            };
            if entry.checked_at.elapsed() < ttl {
                return entry.status.clone();
            }
        }
    }

    let status = if let Some(bin) = resolve_cua_driver_binary_path() {
        match run_cua_version_probe(&bin) {
            Some(version) => HostCuaDriverStatus::Installed {
                binary_path: bin,
                version,
            },
            None => HostCuaDriverStatus::NotInstalled,
        }
    } else {
        let fallback_bin = PathBuf::from(cua_driver_executable_name_for_os(cfg!(windows)));
        match run_cua_version_probe(&fallback_bin) {
            Some(version) => HostCuaDriverStatus::Installed {
                binary_path: fallback_bin,
                version,
            },
            None => HostCuaDriverStatus::NotInstalled,
        }
    };

    let mut slot = cua_probe_cache().lock().unwrap_or_else(|e| e.into_inner());
    *slot = Some(CachedCuaProbe {
        checked_at: Instant::now(),
        status: status.clone(),
    });
    status
}

pub fn spawn_cua_driver_permissions_grant() -> Result<(), String> {
    let bin = resolve_cua_driver_binary_path()
        .unwrap_or_else(|| PathBuf::from(cua_driver_executable_name_for_os(cfg!(windows))));
    let mut cmd = Command::new(&bin);
    cmd.args(["permissions", "grant"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to spawn `{} permissions grant`: {e}", bin.display()))
}

pub fn cua_driver_install_command_for_os(os: &str) -> &'static str {
    match os {
        "windows" => "irm https://cua.ai/driver/install.ps1 | iex",
        _ => "/bin/bash -c \"$(curl -fsSL https://cua.ai/driver/install.sh)\"",
    }
}

pub fn cua_driver_install_command_for_current_os() -> &'static str {
    cua_driver_install_command_for_os(std::env::consts::OS)
}

pub fn cua_driver_docs_url() -> &'static str {
    CUA_DOCS_URL
}

pub fn extract_cua_driver_remote_tool(tool_name: &str) -> Option<&str> {
    let rest = tool_name.strip_prefix("mcp__")?;
    let (server_id, remote) = rest.split_once("__")?;
    if remote.is_empty() {
        return None;
    }
    let norm = server_id.to_ascii_lowercase();
    let is_cua = norm == "cua-driver"
        || norm == "cua_driver"
        || norm.ends_with("-cua-driver")
        || norm.ends_with("_cua_driver");
    is_cua.then_some(remote)
}

pub fn is_cua_driver_mcp_tool_name(tool_name: &str) -> bool {
    extract_cua_driver_remote_tool(tool_name).is_some()
}

pub fn is_cua_driver_read_only_remote_tool(remote_tool: &str, arguments: &Value) -> bool {
    let lower = remote_tool.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "list_apps"
            | "list_windows"
            | "get_window_state"
            | "get_desktop_state"
            | "get_browser_state"
            | "verify_state"
            | "get_guide"
            | "permissions_status"
            | "doctor"
    ) {
        return true;
    }
    if matches!(lower.as_str(), "apps" | "computer" | "browser") {
        if let Some(act) = arguments
            .get("action")
            .or_else(|| arguments.get("op"))
            .and_then(Value::as_str)
        {
            let act_lc = act.trim().to_ascii_lowercase();
            return matches!(
                act_lc.as_str(),
                "list"
                    | "list_apps"
                    | "list_windows"
                    | "state"
                    | "get_state"
                    | "get_window_state"
                    | "get_desktop_state"
                    | "get_browser_state"
                    | "snapshot"
                    | "verify"
                    | "verify_state"
                    | "guide"
                    | "get_guide"
            );
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct ScopedTempDir(PathBuf);

    impl ScopedTempDir {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "cnx-cua-env-test-{}-{}",
                std::process::id(),
                seq
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create temp test dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for ScopedTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn discovers_local_bin_cua_driver_across_unix_and_windows() {
        let tmp = ScopedTempDir::new();
        let home = tmp.path().join("home");
        let local_bin = home.join(".local").join("bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        std::fs::write(local_bin.join("cua-driver"), b"stub").unwrap();

        let roots = CuaDiscoveryEnvRoots {
            home_dir: Some(home.clone()),
            ..Default::default()
        };
        let candidates = discover_cua_driver_dirs_from_roots(None, &roots, false);
        assert!(candidates.contains(&local_bin));

        let base_path = OsString::from("/usr/bin");
        let (found, joined) =
            append_discovered_cua_driver_dir_to_path_entries(&candidates, &base_path, false)
                .expect("should find ~/.local/bin/cua-driver");
        assert_eq!(found, local_bin);
        let split: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(split.last(), Some(&local_bin));

        // Windows `%LOCALAPPDATA%\cua-driver\bin\cua-driver.exe`
        let lad = tmp.path().join("LocalAppData");
        let win_bin = lad.join("cua-driver").join("bin");
        std::fs::create_dir_all(&win_bin).unwrap();
        std::fs::write(win_bin.join("cua-driver.exe"), b"stub").unwrap();
        let win_roots = CuaDiscoveryEnvRoots {
            local_app_data: Some(lad),
            ..Default::default()
        };
        let win_candidates = discover_cua_driver_dirs_from_roots(None, &win_roots, true);
        let (found_win, _) =
            append_discovered_cua_driver_dir_to_path_entries(&win_candidates, &base_path, true)
                .expect("should find LocalAppData cua-driver.exe");
        assert_eq!(found_win, win_bin);
    }

    #[test]
    fn classifies_cua_driver_mcp_tool_names_and_readonly_actions() {
        assert_eq!(
            extract_cua_driver_remote_tool("mcp__cua-driver__get_window_state"),
            Some("get_window_state")
        );
        assert_eq!(
            extract_cua_driver_remote_tool("mcp__antigravity-cua-driver__click"),
            Some("click")
        );
        assert_eq!(
            extract_cua_driver_remote_tool("mcp__playwright__browser_click"),
            None
        );

        assert!(is_cua_driver_read_only_remote_tool(
            "get_window_state",
            &json!({"pid": 100, "window_id": 1})
        ));
        assert!(is_cua_driver_read_only_remote_tool(
            "computer",
            &json!({"action": "get_window_state", "pid": 100})
        ));
        assert!(!is_cua_driver_read_only_remote_tool(
            "click",
            &json!({"pid": 100, "element_token": "s0001:2"})
        ));
        assert!(!is_cua_driver_read_only_remote_tool(
            "computer",
            &json!({"action": "click", "element_token": "s0001:2"})
        ));
    }
}
