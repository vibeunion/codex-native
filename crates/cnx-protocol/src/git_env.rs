use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const HOST_GIT_NOT_INSTALLED_HINT: &str = "host_git_not_installed";

const GIT_WIN_DOWNLOAD_URL: &str = concat!("https", "://", "git-scm.com/download/win");
const GIT_GENERIC_DOWNLOAD_URL: &str = concat!("https", "://", "git-scm.com/downloads");

const INSTALLED_CACHE_TTL: Duration = Duration::from_secs(15);
const NOT_INSTALLED_CACHE_TTL: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostGitStatus {
    Installed {
        binary_path: PathBuf,
        version: String,
    },
    NotInstalled,
}

impl HostGitStatus {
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
pub struct GitDiscoveryEnvRoots {
    pub program_files: Option<PathBuf>,
    pub program_files_x86: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub program_data: Option<PathBuf>,
    pub user_profile: Option<PathBuf>,
    pub brand_name: Option<String>,
}

impl GitDiscoveryEnvRoots {
    pub fn from_env() -> Self {
        Self {
            program_files: std::env::var_os("ProgramFiles")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            program_files_x86: std::env::var_os("ProgramFiles(x86)")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            local_app_data: std::env::var_os("LOCALAPPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            program_data: std::env::var_os("ProgramData")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            user_profile: std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            brand_name: std::env::var("APP_BRAND_NAME")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        }
    }
}

pub fn git_executable_name_for_os(is_windows: bool) -> &'static str {
    if is_windows {
        "git.exe"
    } else {
        "git"
    }
}

pub fn dir_has_git_binary_for_os(dir: &Path, is_windows: bool) -> bool {
    let candidate = dir.join(git_executable_name_for_os(is_windows));
    candidate.is_file()
}

pub fn dir_has_git_binary(dir: &Path) -> bool {
    dir_has_git_binary_for_os(dir, cfg!(windows))
}

fn push_bundled_git_subdirs(out: &mut Vec<PathBuf>, root: &Path) {
    for rel in [
        &["git", "cmd"][..],
        &["git", "bin"][..],
        &["git", "mingw64", "bin"][..],
        &["mingit", "cmd"][..],
        &["mingit", "mingw64", "bin"][..],
        &["PortableGit", "cmd"][..],
        &["mingw64", "bin"][..],
    ] {
        let mut p = root.to_path_buf();
        for seg in rel {
            p.push(seg);
        }
        out.push(p);
    }
}

pub fn discover_git_cmd_dirs_from_roots(
    exe_dir: Option<&Path>,
    extra_install_dirs: &[PathBuf],
    roots: &GitDiscoveryEnvRoots,
    is_windows: bool,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(dir) = exe_dir {
        push_bundled_git_subdirs(&mut candidates, dir);
        if dir.file_name().is_some_and(|n| n == "deps") {
            if let Some(parent) = dir.parent() {
                push_bundled_git_subdirs(&mut candidates, parent);
            }
        }
    }

    for dir in extra_install_dirs {
        push_bundled_git_subdirs(&mut candidates, dir);
    }

    if is_windows {
        let brand = roots.brand_name.as_deref().unwrap_or("Codex Native").trim();
        if let Some(lad) = &roots.local_app_data {
            if !brand.is_empty() {
                push_bundled_git_subdirs(&mut candidates, &lad.join("Programs").join(brand));
            }
            candidates.push(lad.join("Programs").join("Git").join("cmd"));
            candidates.push(lad.join("Programs").join("Git").join("bin"));
            candidates.push(lad.join("Programs").join("Git").join("mingw64").join("bin"));

            let gh_desktop = lad.join("GitHubDesktop");
            if let Ok(entries) = std::fs::read_dir(&gh_desktop) {
                let mut app_dirs: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("app-"))
                    })
                    .collect();
                app_dirs.sort();
                app_dirs.reverse();
                for app_dir in app_dirs {
                    candidates.push(
                        app_dir
                            .join("resources")
                            .join("app")
                            .join("git")
                            .join("cmd"),
                    );
                }
            }
        }

        for pf in [&roots.program_files, &roots.program_files_x86]
            .into_iter()
            .flatten()
        {
            candidates.push(pf.join("Git").join("cmd"));
            candidates.push(pf.join("Git").join("bin"));
            candidates.push(pf.join("Git").join("mingw64").join("bin"));
        }

        if let Some(up) = &roots.user_profile {
            candidates.push(
                up.join("scoop")
                    .join("apps")
                    .join("git")
                    .join("current")
                    .join("cmd"),
            );
            candidates.push(
                up.join("scoop")
                    .join("apps")
                    .join("mingit")
                    .join("current")
                    .join("cmd"),
            );
            candidates.push(up.join("scoop").join("shims"));
        }

        if let Some(pd) = &roots.program_data {
            candidates.push(pd.join("chocolatey").join("bin"));
        }

        for fixed in [
            r"C:\Git\cmd",
            r"D:\Git\cmd",
            r"C:\PortableGit\cmd",
            r"D:\PortableGit\cmd",
        ] {
            candidates.push(PathBuf::from(fixed));
        }

        if let Some(pf) = &roots.program_files {
            let vs_root = pf.join("Microsoft Visual Studio");
            if let Ok(years) = std::fs::read_dir(&vs_root) {
                for year in years.flatten() {
                    if let Ok(editions) = std::fs::read_dir(year.path()) {
                        for edition in editions.flatten() {
                            candidates.push(
                                edition
                                    .path()
                                    .join("Common7")
                                    .join("IDE")
                                    .join("CommonExtensions")
                                    .join("Microsoft")
                                    .join("TeamFoundation")
                                    .join("Team Explorer")
                                    .join("Git")
                                    .join("cmd"),
                            );
                        }
                    }
                }
            }
        }
    } else {
        for unix_dir in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/bin",
            "/snap/bin",
        ] {
            candidates.push(PathBuf::from(unix_dir));
        }
    }

    let mut deduped = Vec::new();
    for dir in candidates {
        let duplicate = deduped.iter().any(|existing: &PathBuf| {
            if is_windows {
                existing
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&dir.to_string_lossy())
            } else {
                existing == &dir
            }
        });
        if !duplicate {
            deduped.push(dir);
        }
    }
    deduped
}

pub fn find_git_dir_in_path_os(current_path: &OsStr, is_windows: bool) -> Option<PathBuf> {
    std::env::split_paths(current_path)
        .find(|dir| !dir.as_os_str().is_empty() && dir_has_git_binary_for_os(dir, is_windows))
}

pub fn append_discovered_git_dir_to_path_entries(
    candidates: &[PathBuf],
    current_path: &OsStr,
    is_windows: bool,
) -> Option<(PathBuf, OsString)> {
    if let Some(existing_dir) = find_git_dir_in_path_os(current_path, is_windows) {
        return Some((existing_dir, current_path.to_os_string()));
    }
    let git_dir = candidates
        .iter()
        .find(|dir| dir_has_git_binary_for_os(dir, is_windows))?
        .clone();
    let mut entries: Vec<PathBuf> = std::env::split_paths(current_path)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    entries.push(git_dir.clone());
    let joined = std::env::join_paths(entries).ok()?;
    Some((git_dir, joined))
}

static GIT_PATH_UPDATE_LOCK: Mutex<()> = Mutex::new(());

/// Ensures `git` (bundled portable MinGit or a standard host installation missing from `PATH`)
/// is reachable on this process's `PATH`. Returns the directory containing `git` when found.
pub fn ensure_host_git_in_process_path(extra_install_dirs: &[PathBuf]) -> Option<PathBuf> {
    let _guard = GIT_PATH_UPDATE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let current_path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(existing) = find_git_dir_in_path_os(&current_path, cfg!(windows)) {
        return Some(existing);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let roots = GitDiscoveryEnvRoots::from_env();
    let candidates = discover_git_cmd_dirs_from_roots(
        exe_dir.as_deref(),
        extra_install_dirs,
        &roots,
        cfg!(windows),
    );
    let (found_dir, joined) =
        append_discovered_git_dir_to_path_entries(&candidates, &current_path, cfg!(windows))?;
    if joined != current_path {
        // SAFETY: Serialized by GIT_PATH_UPDATE_LOCK across the process.
        unsafe { std::env::set_var("PATH", joined) };
        invalidate_host_git_status_cache();
    }
    Some(found_dir)
}

struct CachedGitProbe {
    checked_at: Instant,
    status: HostGitStatus,
}

fn git_probe_cache() -> &'static Mutex<Option<CachedGitProbe>> {
    static CACHE: OnceLock<Mutex<Option<CachedGitProbe>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub fn invalidate_host_git_status_cache() {
    let mut slot = git_probe_cache().lock().unwrap_or_else(|e| e.into_inner());
    *slot = None;
}

fn run_git_version_probe(git_bin: &Path) -> Option<String> {
    let mut cmd = Command::new(git_bin);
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

pub fn probe_host_git_status() -> HostGitStatus {
    {
        let slot = git_probe_cache().lock().unwrap_or_else(|e| e.into_inner());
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

    let discovered_dir = ensure_host_git_in_process_path(&[]);
    let status = if let Some(dir) = discovered_dir {
        let bin = dir.join(git_executable_name_for_os(cfg!(windows)));
        match run_git_version_probe(&bin) {
            Some(version) => HostGitStatus::Installed {
                binary_path: bin,
                version,
            },
            None => HostGitStatus::NotInstalled,
        }
    } else {
        let fallback_bin = PathBuf::from(git_executable_name_for_os(cfg!(windows)));
        match run_git_version_probe(&fallback_bin) {
            Some(version) => HostGitStatus::Installed {
                binary_path: fallback_bin,
                version,
            },
            None => HostGitStatus::NotInstalled,
        }
    };

    let mut slot = git_probe_cache().lock().unwrap_or_else(|e| e.into_inner());
    *slot = Some(CachedGitProbe {
        checked_at: Instant::now(),
        status: status.clone(),
    });
    status
}

pub fn git_install_command_for_os(os: &str) -> &'static str {
    match os {
        "windows" => "winget install --id Git.Git -e --source winget",
        "macos" => "xcode-select --install",
        _ => "sudo apt-get update && sudo apt-get install -y git",
    }
}

pub fn git_install_command_for_current_os() -> &'static str {
    git_install_command_for_os(std::env::consts::OS)
}

pub fn git_download_url_for_os(os: &str) -> &'static str {
    if os == "windows" {
        GIT_WIN_DOWNLOAD_URL
    } else {
        GIT_GENERIC_DOWNLOAD_URL
    }
}

pub fn git_download_url_for_current_os() -> &'static str {
    git_download_url_for_os(std::env::consts::OS)
}

pub fn git_remediation_en() -> String {
    format!(
        "Install Git (`{}`) or download from {} — takes effect immediately without restarting.",
        git_install_command_for_current_os(),
        git_download_url_for_current_os(),
    )
}

pub fn git_remediation_zh() -> String {
    format!(
        "请先安装 Git（推荐终端执行 `{}`，或前往 {} 下载安装），安装后无需重启应用即可自动识别。",
        git_install_command_for_current_os(),
        git_download_url_for_current_os(),
    )
}

pub fn git_missing_agent_system_prompt_notice() -> String {
    format!(
        "\n\nHost Environment Constraint — Git Not Installed:\n\
        - `git` is currently NOT installed on this machine (`Git: not installed`).\n\
        - NEVER invoke `git` directly and NEVER generate or execute Python, PowerShell, CMD, Node, or Bash helper scripts (such as `subprocess.run(['git', ...])` or `os.system('git ...')`) that spawn `git` — doing so will fail immediately with `FileNotFoundError: [WinError 2]` / `command not found`.\n\
        - For local workspace inspection and edits, use native tools (`read_file`, `list_dir`, `grep_search`, `edit_file`, `write_file`, `apply_patch`). If you only need basic repository metadata from an existing `.git` folder, read `.git/HEAD`, `.git/config`, `.git/packed-refs`, or `.git/FETCH_HEAD` directly as plain text files with `read_file`.\n\
        - If the user's task requires actual Git CLI operations (`git clone`, `git pull`, `git fetch`, `git log`, `git commit`, `git push`), stop immediately without retrying scripts and inform the user that Git is not installed on this machine, providing the install command `{}` (or download URL {}).",
        git_install_command_for_current_os(),
        git_download_url_for_current_os(),
    )
}

pub fn format_missing_git_hint_line() -> String {
    format!(
        "[hint: {} — Git is NOT installed on this machine; stop retrying Python/shell scripts that spawn git and guide the user to install Git via `{}` ({})]",
        HOST_GIT_NOT_INSTALLED_HINT,
        git_install_command_for_current_os(),
        git_download_url_for_current_os(),
    )
}

pub fn format_missing_git_preflight_error(invoked_command: &str) -> String {
    let preview: String = invoked_command.trim().chars().take(160).collect();
    format!(
        "Git CLI (`git`) is not installed on this machine (pre-flight check blocked `{preview}`).\n\
         Install Git with `{}` (or download from {}) and retry.\n\
         Do NOT work around this by generating Python/PowerShell/Bash scripts that spawn `git`.\n\
         {}",
        git_install_command_for_current_os(),
        git_download_url_for_current_os(),
        format_missing_git_hint_line(),
    )
}

pub fn is_direct_git_program(program: &str) -> bool {
    let trimmed = program.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return false;
    }
    let file_name = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    file_name == "git" || file_name == "git.exe"
}

fn is_env_assignment_token(tok: &str) -> bool {
    let Some(eq_idx) = tok.find('=') else {
        return false;
    };
    if eq_idx == 0 {
        return false;
    }
    tok[..eq_idx]
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn shell_command_directly_invokes_git(command: &str) -> bool {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("command -v git")
        || lower.contains("which git")
        || lower.contains("where git")
        || lower.contains("where.exe git")
        || lower.contains("type git")
    {
        return false;
    }
    for segment in trimmed.split([';', '\n', '|', '&']) {
        let seg = segment.trim().trim_start_matches('(').trim();
        if seg.is_empty() || seg.starts_with('#') {
            continue;
        }
        for tok in seg.split_whitespace() {
            let clean = tok.trim_matches('"').trim_matches('\'');
            if clean.is_empty() || is_env_assignment_token(clean) {
                continue;
            }
            if clean == "env" || clean == "time" || clean == "nohup" {
                continue;
            }
            if is_direct_git_program(clean) {
                return true;
            }
            break;
        }
    }
    false
}

pub fn script_invokes_git_subprocess(script_text: &str) -> bool {
    let lower = script_text.to_ascii_lowercase();
    let has_subproc = lower.contains("subprocess.")
        || lower.contains("os.system")
        || lower.contains("os.popen")
        || lower.contains("shutil.which")
        || lower.contains("child_process")
        || lower.contains("execsync")
        || lower.contains("spawnsync")
        || lower.contains("start-process");
    let has_git_token = lower.contains("'git'")
        || lower.contains("\"git\"")
        || lower.contains("'git.exe'")
        || lower.contains("\"git.exe\"")
        || lower.contains("\\git.exe")
        || lower.contains("/git.exe")
        || lower.contains("/bin/git")
        || lower.contains("git -c ")
        || lower.contains("fetch_head")
        || lower.contains("rev-parse");
    if has_subproc && has_git_token {
        return true;
    }
    for needle in [
        "subprocess.run([git",
        "subprocess.popen([git",
        "subprocess.check_output([git",
        "subprocess.call([git",
    ] {
        if lower.contains(needle) {
            return true;
        }
    }
    false
}

pub fn looks_like_missing_git_failure(
    command_summary: &str,
    referenced_script_body: Option<&str>,
    combined_output: &str,
    host_git_installed: bool,
) -> bool {
    let lower_out = combined_output.to_ascii_lowercase();
    if lower_out.contains(HOST_GIT_NOT_INSTALLED_HINT) {
        return true;
    }

    let explicit_git_not_found = lower_out.contains("git: command not found")
        || lower_out.contains("git.exe: command not found")
        || lower_out.contains("'git' is not recognized")
        || lower_out.contains("\"git\" is not recognized")
        || lower_out.contains("no such file or directory: 'git'")
        || lower_out.contains("no such file or directory: \"git\"")
        || lower_out.contains("no such file or directory: 'git.exe'")
        || combined_output.contains("无法将“git”项识别")
        || combined_output.contains("无法将\"git\"项识别");
    if explicit_git_not_found {
        return true;
    }

    if host_git_installed {
        return false;
    }

    let missing_binary_error = lower_out.contains("winerror 2")
        || lower_out.contains("filenotfounderror")
        || lower_out.contains("os error 2")
        || lower_out.contains("no such file or directory")
        || lower_out.contains("command not found")
        || lower_out.contains("is not recognized as")
        || combined_output.contains("系统找不到指定的文件");

    if !missing_binary_error {
        return false;
    }

    if is_direct_git_program(command_summary) || shell_command_directly_invokes_git(command_summary)
    {
        return true;
    }

    if referenced_script_body.is_some_and(script_invokes_git_subprocess) {
        return true;
    }

    lower_out.contains("[git,")
        || lower_out.contains("['git'")
        || lower_out.contains("[\"git\"")
        || lower_out.contains("git.exe")
        || lower_out.contains("fetch_head")
        || lower_out.contains("'-c'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct ScopedTempDir(PathBuf);

    impl ScopedTempDir {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "cnx-git-env-test-{}-{}",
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
    fn discovers_bundled_and_system_git_dirs_and_appends_to_path() {
        let tmp = ScopedTempDir::new();
        let exe_dir = tmp.path().join("app");
        let lad = tmp.path().join("LocalAppData");
        let pf = tmp.path().join("ProgramFiles");
        let sys_git_cmd = pf.join("Git").join("cmd");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&sys_git_cmd).unwrap();
        std::fs::write(sys_git_cmd.join("git.exe"), b"stub").unwrap();

        let roots = GitDiscoveryEnvRoots {
            program_files: Some(pf.clone()),
            local_app_data: Some(lad),
            brand_name: Some("Anyong".to_string()),
            ..Default::default()
        };

        let candidates = discover_git_cmd_dirs_from_roots(Some(&exe_dir), &[], &roots, true);
        assert!(candidates.contains(&exe_dir.join("git").join("cmd")));
        assert!(candidates.contains(&sys_git_cmd));

        let empty_path = OsString::from(tmp.path().join("other_bin").as_os_str());
        let (found, joined) =
            append_discovered_git_dir_to_path_entries(&candidates, &empty_path, true)
                .expect("should discover ProgramFiles\\Git\\cmd");
        assert_eq!(found, sys_git_cmd);
        let split: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(split.last(), Some(&sys_git_cmd));

        // Bundled portable MinGit takes precedence when present beside the executable.
        let bundled_cmd = exe_dir.join("git").join("cmd");
        std::fs::create_dir_all(&bundled_cmd).unwrap();
        std::fs::write(bundled_cmd.join("git.exe"), b"portable").unwrap();
        let (found_bundled, _) =
            append_discovered_git_dir_to_path_entries(&candidates, &empty_path, true)
                .expect("should prefer bundled git\\cmd");
        assert_eq!(found_bundled, bundled_cmd);
    }

    #[test]
    fn detects_direct_and_shell_git_invocations_without_false_positives() {
        assert!(is_direct_git_program("git"));
        assert!(is_direct_git_program("git.exe"));
        assert!(is_direct_git_program(r"C:\Program Files\Git\cmd\git.exe"));
        assert!(!is_direct_git_program("python"));
        assert!(!is_direct_git_program("github-cli"));

        assert!(shell_command_directly_invokes_git("git status -sb"));
        assert!(shell_command_directly_invokes_git(
            "cd /d/repo && GIT_PAGER=cat git log -1"
        ));
        assert!(!shell_command_directly_invokes_git(
            "command -v git || true"
        ));
        assert!(!shell_command_directly_invokes_git("which git"));
        assert!(!shell_command_directly_invokes_git(
            "python status_check6.py"
        ));
    }

    #[test]
    fn classifies_python_winerror2_git_subprocess_failure_from_issue_465() {
        let script = r#"
import subprocess
GIT = "git"
REPO = r"D:\workspace\demo"
r2 = subprocess.run([GIT, '-C', REPO, 'log', '-1', '--format=%ci %s', 'FETCH_HEAD'], capture_output=True)
"#;
        let stderr = r#"Traceback (most recent call last):
  File "D:\AppData\Codex Native\status_check6.py", line 34, in <module>
    r2 = subprocess.run([GIT, '-C', REPO, 'log', '-1', '--format=%ci %s', 'FETCH_HEAD'], capture_output=True)
  File "subprocess.py", line 1026, in __init__
    self._execute_child(args, executable, preexec_fn, close_fds)
FileNotFoundError: [WinError 2] 系统找不到指定的文件。"#;

        assert!(script_invokes_git_subprocess(script));
        assert!(looks_like_missing_git_failure(
            "python status_check6.py",
            Some(script),
            stderr,
            false
        ));
        // Also detected directly from traceback line even when script file was already deleted.
        assert!(looks_like_missing_git_failure(
            "python status_check6.py",
            None,
            stderr,
            false
        ));
        // Unrelated Python FileNotFoundError on missing data.json must NOT be misclassified as missing Git.
        let unrelated = r#"Traceback (most recent call last):
  File "parse.py", line 4, in <module>
    open("missing_report.json")
FileNotFoundError: [Errno 2] No such file or directory: 'missing_report.json'"#;
        assert!(!looks_like_missing_git_failure(
            "python parse.py",
            Some("open('missing_report.json')"),
            unrelated,
            false
        ));
    }
}
