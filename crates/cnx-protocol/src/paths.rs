use std::fs;
use std::path::{Path, PathBuf};

pub fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Queries the Windows Mandatory Integrity Control (MIC) RID of the current process token
/// (e.g. `0x1000` Low, `0x2000` Medium, `0x3000` High). Returns `None` on non-Windows.
pub fn current_process_integrity_rid() -> Option<u32> {
    #[cfg(windows)]
    {
        windows_integrity::current_process_integrity_rid()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Returns `true` when the current Windows process is running below Medium Integrity (`RID < 0x2000`),
/// where Windows MIC `No-Write-Up` blocks writes to normal Medium-IL user directories (`os error 5`).
pub fn is_current_process_low_integrity() -> bool {
    current_process_integrity_rid().is_some_and(|rid| rid < 0x2000)
}

/// Normalizes `dir` and its descendants to Windows Medium Integrity (`(OI)(CI)M`) via hidden
/// `icacls.exe`, clearing accidental Low-IL `(OI)(CI)L` inheritance on install or state trees.
pub fn ensure_windows_medium_integrity_tree(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        if !dir.exists() {
            return false;
        }
        let mut cmd = std::process::Command::new("icacls.exe");
        crate::process::hide_std_console_window(&mut cmd);
        cmd.arg(dir)
            .args(["/setintegritylevel", "(OI)(CI)M", "/T", "/C", "/Q"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        true
    }
}

/// Returns `%USERPROFILE%\AppData\LocalLow` when derivable from Windows environment variables.
pub fn windows_locallow_parent_dir() -> Option<PathBuf> {
    if let Some(profile) = std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return Some(profile.join("AppData").join("LocalLow"));
    }
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .and_then(|local| local.parent().map(|appdata| appdata.join("LocalLow")))
}

pub fn default_fallback_parent_dirs() -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(4);
    let mut push_unique = |cand: Option<PathBuf>| {
        if let Some(p) = cand.filter(|p| !p.as_os_str().is_empty()) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    };
    push_unique(
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
    );
    push_unique(
        std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
    );
    if cfg!(windows) || is_current_process_low_integrity() {
        push_unique(windows_locallow_parent_dir());
    }
    push_unique(Some(std::env::temp_dir()));
    out
}

/// Returns ordered user-writable fallback managed state roots distinct from `current_root`
/// (on Windows: `%LOCALAPPDATA%\codex-native`, `%USERPROFILE%\AppData\LocalLow\codex-native`,
/// then `%TEMP%\codex-native`). `LocalLow` carries `(OI)(CI)LW` so even a Low-IL process can
/// persist sessions and settings without `ERROR_ACCESS_DENIED (os error 5)`.
pub fn default_fallback_managed_data_dirs(current_root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for parent in default_fallback_parent_dirs() {
        let mut fallback = parent.join("codex-native");
        if fallback == current_root {
            fallback = parent.join("codex-native-user");
        }
        if fallback != current_root && !out.contains(&fallback) {
            out.push(fallback);
        }
    }
    out
}

/// Returns the highest-priority fallback managed state root distinct from `current_root`.
pub fn default_fallback_managed_data_dir(current_root: &Path) -> Option<PathBuf> {
    default_fallback_managed_data_dirs(current_root)
        .into_iter()
        .next()
}

pub fn default_managed_data_dir() -> Option<PathBuf> {
    let explicit = std::env::var_os("APP_STATE_DIR")
        .or_else(|| std::env::var_os("CODEX_NATIVE_STATE_DIR"))
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    if explicit.is_some() {
        return explicit;
    }
    static DEFAULT_DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DEFAULT_DIR
        .get_or_init(|| {
            let primary = resolve_managed_data_dir(None, user_home_dir())?;
            let fallbacks = default_fallback_parent_dirs();
            Some(ensure_writable_managed_data_dir_candidates(
                primary, &fallbacks,
            ))
        })
        .clone()
}

pub fn resolve_managed_data_dir(
    explicit_root: Option<PathBuf>,
    home_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(root) = explicit_root.filter(|path| !path.as_os_str().is_empty()) {
        return Some(root);
    }
    home_dir
        .filter(|path| !path.as_os_str().is_empty())
        .map(|home| home.join(".local").join("share").join("codex-native"))
}

#[cfg_attr(not(unix), allow(clippy::permissions_set_readonly_false))]
fn clear_readonly_attr(path: &Path) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        if mode & 0o200 == 0 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o200));
        }
    }
    #[cfg(not(unix))]
    {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn probe_dir_write(dir: &Path) -> bool {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let probe = dir.join(format!(".cnx-write-probe-{}-{nanos}", std::process::id()));
    let ok = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if ok {
        let _ = fs::remove_file(&probe);
    }
    ok
}

fn file_denies_write(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    clear_readonly_attr(path);
    matches!(
        fs::OpenOptions::new().write(true).open(path),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
    )
}

/// Verifies that a per-workspace state directory (`<root>/<ws_hash>`) and its lock/metadata files
/// are writable by the current user process.
pub fn is_workspace_state_dir_writable(sub: &Path) -> bool {
    if sub.exists() {
        if !sub.is_dir() {
            return false;
        }
        let lock_path = sub.join("desktop.lock");
        let json_path = sub.join("desktop.json");
        clear_readonly_attr(&lock_path);
        if !probe_dir_write(sub)
            || file_denies_write(&lock_path)
            || file_denies_write(&json_path)
            || lock_path.is_dir()
        {
            return false;
        }
        let sessions_dir = sub.join("sessions");
        if sessions_dir.exists() {
            if !sessions_dir.is_dir() || !probe_dir_write(&sessions_dir) {
                return false;
            }
            match fs::read_dir(&sessions_dir) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_file()
                            && matches!(
                                path.extension().and_then(|e| e.to_str()),
                                Some("json" | "jsonl")
                            )
                            && file_denies_write(&path)
                        {
                            return false;
                        }
                    }
                }
                Err(_) => return false,
            }
        }
        return true;
    }
    sub.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .is_some_and(|parent| fs::create_dir_all(parent).is_ok() && probe_dir_write(parent))
}

/// Copies readable workspace history (excluding `.lock` / `.tmp` files) from `src_ws_dir` to
/// `dst_ws_dir` when isolating an unwritable workspace folder into a user-writable fallback root.
pub fn migrate_workspace_state_dir(src_ws_dir: &Path, dst_ws_dir: &Path) -> bool {
    if fs::create_dir_all(dst_ws_dir).is_err() || !probe_dir_write(dst_ws_dir) {
        return false;
    }
    if src_ws_dir.is_dir() {
        copy_readable_state_tree(src_ws_dir, dst_ws_dir, 0);
    }
    true
}

fn is_state_tree_writable(root: &Path) -> bool {
    if fs::create_dir_all(root).is_err() || !probe_dir_write(root) {
        return false;
    }
    clear_readonly_attr(&root.join("projects.lock"));
    if file_denies_write(&root.join("projects.lock"))
        || file_denies_write(&root.join("projects.json"))
        || file_denies_write(&root.join("providers.json"))
        || file_denies_write(&root.join("credentials.json"))
        || file_denies_write(&root.join(".dpapi_master_key"))
        || file_denies_write(&root.join("skill_i18n_cache.json"))
    {
        return false;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let sub = entry.path();
            if !sub.is_dir() {
                continue;
            }
            if !is_workspace_state_dir_writable(&sub) {
                return false;
            }
        }
    }
    true
}

fn is_retryable_replace_error(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(err.raw_os_error(), Some(5 | 32 | 33))
}

fn write_target_in_place(target: &Path, payload: &[u8], sync: bool) -> std::io::Result<()> {
    clear_readonly_attr(target);
    // On Windows, opening an existing hidden/system file with CREATE_ALWAYS fails with
    // ERROR_ACCESS_DENIED (os error 5), whereas TRUNCATE_EXISTING on an existing file succeeds.
    let mut existing_opts = fs::OpenOptions::new();
    existing_opts.write(true).truncate(true);
    let mut direct = match existing_opts.open(target) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let mut create_opts = fs::OpenOptions::new();
            create_opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                create_opts.mode(0o600);
            }
            create_opts.open(target)?
        }
        Err(err) => return Err(err),
    };
    use std::io::Write as _;
    direct.write_all(payload)?;
    if sync {
        direct.sync_all()?;
    }
    Ok(())
}

/// Removes `path` if it exists, clearing any read-only attribute first so Windows
/// `ERROR_ACCESS_DENIED (os error 5)` on read-only state/credential files does not fail cleanup.
pub fn remove_file_clearing_readonly(path: &Path) -> std::io::Result<()> {
    clear_readonly_attr(path);
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Atomically replaces `target` with `payload` using a temp file created in `parent`.
/// Preserves existing file permissions on Unix when `target` already exists.
pub fn atomic_replace_bytes(
    parent: &Path,
    target: &Path,
    payload: &[u8],
    sync: bool,
) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fs::create_dir_all(parent)?;
    let stem = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(".{stem}.{}.{seq}.tmp", std::process::id()));

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mode = fs::metadata(target)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0o600);
        options.mode(mode);
    }

    let mut temp_file = options.open(&temp)?;
    let stage = (|| -> std::io::Result<()> {
        temp_file.write_all(payload)?;
        if sync {
            temp_file.sync_all()?;
        }
        Ok(())
    })();
    drop(temp_file);
    if let Err(err) = stage {
        let _ = fs::remove_file(&temp);
        return Err(err);
    }

    match fs::rename(&temp, target) {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = remove_file_clearing_readonly(target);
            if fs::rename(&temp, target).is_ok() {
                return Ok(());
            }
            let _ = fs::remove_file(&temp);
            write_target_in_place(target, payload, sync)
        }
    }
}

/// Atomically writes `payload` to `target` with private permissions (`0o700` dir / `0o600` file
/// on Unix), automatic read-only attribute clearing, exponential backoff retries across Windows
/// `os error 5` / `32` / `33` (antivirus / indexer transient locks), and in-place write+sync
/// fallback when `MoveFileExW` atomic replace is blocked by endpoint security filters.
pub fn write_atomic_file_secure(target: &Path, payload: &[u8], sync: bool) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    const RETRY_DELAYS_MS: [u64; 6] = [10, 20, 40, 80, 150, 250];

    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let stem = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("state");
    let temp = parent.join(format!(".{stem}.{}.{seq}.{nanos}.tmp", std::process::id()));

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut temp_file = match options.open(&temp) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            if write_target_in_place(target, payload, sync).is_ok() {
                return Ok(());
            }
            return Err(err);
        }
        Err(err) => return Err(err),
    };

    let write_stage = (|| -> std::io::Result<()> {
        temp_file.write_all(payload)?;
        if sync {
            temp_file.sync_all()?;
        }
        Ok(())
    })();
    drop(temp_file);
    if let Err(err) = write_stage {
        let _ = fs::remove_file(&temp);
        return Err(err);
    }

    let mut last_err = match fs::rename(&temp, target) {
        Ok(()) => return Ok(()),
        Err(err) => err,
    };

    if is_retryable_replace_error(&last_err) {
        clear_readonly_attr(target);
        clear_readonly_attr(&temp);
        for delay_ms in RETRY_DELAYS_MS {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            clear_readonly_attr(target);
            clear_readonly_attr(&temp);
            match fs::rename(&temp, target) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    last_err = err;
                    if !is_retryable_replace_error(&last_err) {
                        break;
                    }
                }
            }
        }
        if is_retryable_replace_error(&last_err) {
            if write_target_in_place(target, payload, sync).is_ok() {
                let _ = fs::remove_file(&temp);
                return Ok(());
            }
            // When the parent directory allows deletion (e.g. FILE_DELETE_CHILD on Windows)
            // but the existing target file has a restrictive ACL denying in-place write,
            // unlinking target and renaming the already-synced temp file recovers cleanly.
            if remove_file_clearing_readonly(target).is_ok() && fs::rename(&temp, target).is_ok() {
                return Ok(());
            }
        }
    }

    let _ = fs::remove_file(&temp);
    Err(last_err)
}

fn copy_readable_state_tree(src: &Path, dst: &Path, depth: usize) {
    if depth > 4 || !src.is_dir() {
        return;
    }
    if fs::create_dir_all(dst).is_err() {
        return;
    }
    let Ok(entries) = fs::read_dir(src) else {
        return;
    };
    for entry in entries.flatten() {
        let src_path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.ends_with(".lock")
            || name_str.ends_with(".tmp")
            || name_str.starts_with(".cnx-write-probe-")
        {
            continue;
        }
        let dst_path = dst.join(&name);
        if src_path.is_dir() {
            copy_readable_state_tree(&src_path, &dst_path, depth + 1);
        } else if src_path.is_file() && !dst_path.exists() && fs::copy(&src_path, &dst_path).is_ok()
        {
            clear_readonly_attr(&dst_path);
        }
    }
}

/// Ensures the managed state directory is writable across an ordered chain of fallback parents
/// (for example `%LOCALAPPDATA%` -> `%USERPROFILE%\AppData\LocalLow` -> `%TEMP%` on Windows),
/// migrating readable history into the first fully writable candidate.
pub fn ensure_writable_managed_data_dir_candidates(
    primary: PathBuf,
    fallback_parents: &[PathBuf],
) -> PathBuf {
    if is_state_tree_writable(&primary) {
        return primary;
    }
    let mut readable_sources = vec![primary.clone()];
    for parent in fallback_parents {
        if parent.as_os_str().is_empty() {
            continue;
        }
        let mut fallback = parent.join("codex-native");
        if fallback == primary {
            fallback = parent.join("codex-native-user");
        }
        if is_state_tree_writable(&fallback) {
            for src in &readable_sources {
                if src != &fallback && src.is_dir() {
                    copy_readable_state_tree(src, &fallback, 0);
                }
            }
            return fallback;
        }
        if fallback.is_dir() && !readable_sources.contains(&fallback) {
            readable_sources.push(fallback);
        }
    }
    primary
}

/// Ensures the managed state directory is writable, falling back to `<fallback_parent>/codex-native`
/// (e.g. `%LOCALAPPDATA%\codex-native` on Windows) and migrating readable history if the primary
/// `.local/share/codex-native` tree has broken or Administrator-owned permissions.
pub fn ensure_writable_managed_data_dir(
    primary: PathBuf,
    fallback_parent: Option<PathBuf>,
) -> PathBuf {
    match fallback_parent.filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => ensure_writable_managed_data_dir_candidates(primary, &[parent]),
        None => {
            let _ = is_state_tree_writable(&primary);
            primary
        }
    }
}

#[cfg(windows)]
mod windows_integrity {
    use core::ffi::c_void;
    use std::ptr::null_mut;

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_INTEGRITY_LEVEL_CLASS: u32 = 25;

    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut c_void,
        attributes: u32,
    }

    #[repr(C)]
    struct TokenMandatoryLabel {
        label: SidAndAttributes,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn CloseHandle(handle: isize) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(
            process_handle: isize,
            desired_access: u32,
            token_handle: *mut isize,
        ) -> i32;
        fn GetTokenInformation(
            token_handle: isize,
            token_information_class: u32,
            token_information: *mut c_void,
            token_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
        fn GetSidSubAuthorityCount(psid: *mut c_void) -> *mut u8;
        fn GetSidSubAuthority(psid: *mut c_void, n_sub_authority: u32) -> *mut u32;
    }

    struct HandleGuard(isize);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: Valid Win32 token handle opened by `OpenProcessToken`.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    pub(super) fn current_process_integrity_rid() -> Option<u32> {
        let mut token: isize = 0;
        // SAFETY: `GetCurrentProcess` pseudo-handle passed to `OpenProcessToken`.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0
            || token == 0
        {
            return None;
        }
        let _guard = HandleGuard(token);
        let mut needed: u32 = 0;
        // SAFETY: First call queries required buffer size for `TokenIntegrityLevel`.
        unsafe {
            let _ = GetTokenInformation(
                token,
                TOKEN_INTEGRITY_LEVEL_CLASS,
                null_mut(),
                0,
                &mut needed,
            );
        }
        if needed == 0 || needed > 4096 {
            return None;
        }
        let mut aligned = vec![0u64; (needed as usize).div_ceil(8)];
        // SAFETY: `aligned` is 8-byte aligned and holds at least `needed` bytes.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TOKEN_INTEGRITY_LEVEL_CLASS,
                aligned.as_mut_ptr().cast::<c_void>(),
                needed,
                &mut needed,
            )
        };
        if ok == 0 {
            return None;
        }
        // SAFETY: `TokenMandatoryLabel` was populated by `GetTokenInformation`.
        unsafe {
            let tml = &*(aligned.as_ptr().cast::<TokenMandatoryLabel>());
            if tml.label.sid.is_null() {
                return None;
            }
            let count_ptr = GetSidSubAuthorityCount(tml.label.sid);
            if count_ptr.is_null() {
                return None;
            }
            let count = u32::from(*count_ptr);
            if count == 0 {
                return None;
            }
            let rid_ptr = GetSidSubAuthority(tml.label.sid, count - 1);
            if rid_ptr.is_null() {
                return None;
            }
            Some(*rid_ptr)
        }
    }
}

/// Strips Windows extended-length verbatim prefixes (`\\?\C:\...` -> `C:\...` and
/// `\\?\UNC\server\share\...` -> `\\server\share\...`) when safe (< 248 chars and no trailing
/// space/dot), preventing Rust/Win32 `Prefix::VerbatimDisk` rejections when joining `/` relative
/// paths or comparing canonicalized and non-canonicalized paths.
pub fn strip_windows_verbatim_str(raw: &str) -> Option<String> {
    if let Some(unc_tail) = raw.strip_prefix(r"\\?\UNC\") {
        if unc_tail.len() < 248 && !unc_tail.ends_with(['.', ' ']) {
            return Some(format!(r"\\{unc_tail}"));
        }
        return None;
    }
    if let Some(disk_tail) = raw.strip_prefix(r"\\?\") {
        let bytes = disk_tail.as_bytes();
        let is_drive = bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/');
        if is_drive && disk_tail.len() < 248 && !disk_tail.ends_with(['.', ' ']) {
            return Some(disk_tail.to_string());
        }
    }
    None
}

pub fn strip_windows_verbatim_path(path: PathBuf) -> PathBuf {
    if let Some(raw) = path.to_str() {
        if let Some(stripped) = strip_windows_verbatim_str(raw) {
            return PathBuf::from(stripped);
        }
    }
    path
}

/// Canonicalizes `path` and removes any safely-removable Windows `\\?\` verbatim prefix so
/// subsequent `Path` joins, `.parent()`, `.starts_with()`, and `.strip_prefix()` work uniformly.
pub fn canonicalize_clean(path: &Path) -> std::io::Result<PathBuf> {
    fs::canonicalize(path).map(strip_windows_verbatim_path)
}

/// Joins a relative path (which may contain `/` or `\` separators on any OS) onto `base`
/// component-by-component so Windows verbatim `\\?\` bases never treat `"a/b/c"` as a single
/// literal filename component.
pub fn join_relative_components(base: &Path, rel: &Path) -> PathBuf {
    if rel.is_absolute() {
        return rel.to_path_buf();
    }
    let mut out = base.to_path_buf();
    let raw = rel.to_string_lossy();
    for seg in raw.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if out != base {
                out.pop();
            } else {
                out.push("..");
            }
        } else {
            out.push(seg);
        }
    }
    out
}

pub fn read_contained_utf8(root: &Path, candidate: &Path, max_bytes: usize) -> Option<String> {
    use std::io::Read as _;

    let canonical_root = canonicalize_clean(root).ok()?;
    let canonical_target = canonicalize_clean(candidate).ok()?;
    if !canonical_target.starts_with(&canonical_root) {
        return None;
    }
    let metadata = fs::metadata(&canonical_target).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let file = fs::File::open(&canonical_target).ok()?;
    let read_limit = max_bytes.saturating_add(4);
    let mut raw = Vec::new();
    file.take(read_limit as u64).read_to_end(&mut raw).ok()?;
    let truncated_by_size = raw.len() > max_bytes || metadata.len() > max_bytes as u64;
    if raw.len() > max_bytes {
        raw.truncate(max_bytes);
        // Strip up to 3 trailing bytes if truncation split a multi-byte UTF-8 sequence.
        let mut cut = raw.len();
        for _ in 0..3 {
            if std::str::from_utf8(&raw[..cut]).is_ok() || cut == 0 {
                break;
            }
            cut -= 1;
        }
        raw.truncate(cut);
    }
    let text = String::from_utf8(raw).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !truncated_by_size && trimmed.len() <= max_bytes {
        return Some(trimmed.to_string());
    }
    let mut end = max_bytes.min(trimmed.len());
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    Some(format!("{}\n… [truncated]", trimmed[..end].trim_end()))
}

#[cfg(test)]
mod tests {
    use super::{
        join_relative_components, resolve_managed_data_dir, strip_windows_verbatim_path,
        strip_windows_verbatim_str,
    };
    use std::path::{Path, PathBuf};

    #[test]
    fn explicit_root_overrides_home_dir() {
        let resolved = resolve_managed_data_dir(
            Some(PathBuf::from("/tmp/custom-state")),
            Some(PathBuf::from("/Users/test")),
        );
        assert_eq!(resolved, Some(PathBuf::from("/tmp/custom-state")));
    }

    #[test]
    fn empty_explicit_root_falls_back_to_home() {
        let resolved =
            resolve_managed_data_dir(Some(PathBuf::new()), Some(PathBuf::from("/Users/test")));
        assert_eq!(
            resolved,
            Some(PathBuf::from("/Users/test/.local/share/codex-native"))
        );
    }

    #[test]
    fn empty_home_returns_none() {
        assert_eq!(resolve_managed_data_dir(None, Some(PathBuf::new())), None);
        assert_eq!(resolve_managed_data_dir(None, None), None);
    }

    #[test]
    fn strips_windows_verbatim_prefixes_and_joins_posix_rel_segments_cleanly() {
        assert_eq!(
            strip_windows_verbatim_str(r"\\?\C:\Users\runneradmin\AppData\Local\Temp\.tmp123"),
            Some(r"C:\Users\runneradmin\AppData\Local\Temp\.tmp123".into())
        );
        assert_eq!(
            strip_windows_verbatim_str(r"\\?\UNC\filesrv\team\repo"),
            Some(r"\\filesrv\team\repo".into())
        );
        assert_eq!(strip_windows_verbatim_str("/Users/zhd/repo"), None);
        assert_eq!(
            strip_windows_verbatim_path(PathBuf::from(r"\\?\D:\work\codex-native")),
            PathBuf::from(r"D:\work\codex-native")
        );

        let joined =
            join_relative_components(Path::new("/ws"), Path::new("packages/web/src/App.tsx"));
        assert_eq!(
            joined
                .strip_prefix(Path::new("/ws"))
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/"),
            "packages/web/src/App.tsx"
        );
        assert_eq!(
            joined
                .parent()
                .unwrap()
                .strip_prefix(Path::new("/ws"))
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/"),
            "packages/web/src"
        );
    }

    #[test]
    fn read_contained_utf8_truncates_on_char_boundary() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pi_protocol_paths_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("utf8.txt");
        let content = "你好世界".repeat(20); // 240 bytes
        std::fs::write(&file, &content).unwrap();
        let read = super::read_contained_utf8(&dir, &file, 25).expect("should read");
        assert!(read.ends_with("… [truncated]"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_writable_managed_data_dir_keeps_writable_or_migrates_to_fallback() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("cnx_writable_dir_test_{nanos}"));
        let primary = base.join("primary");
        let fallback_parent = base.join("localappdata");

        // Writable primary is kept directly.
        let chosen =
            super::ensure_writable_managed_data_dir(primary.clone(), Some(fallback_parent.clone()));
        assert_eq!(chosen, primary);

        // Seed readable state files, then lock primary directory on Unix to simulate ACL denial.
        let sub = primary.join("0123456789abcdef");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(primary.join("projects.json"), br#"{"entries":[]}"#).unwrap();
        std::fs::write(sub.join("desktop.json"), br#"{"store_revision":1}"#).unwrap();
        std::fs::write(sub.join("desktop.lock"), b"").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
            let migrated = super::ensure_writable_managed_data_dir(
                primary.clone(),
                Some(fallback_parent.clone()),
            );
            std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(migrated, fallback_parent.join("codex-native"));
            assert!(migrated.join("projects.json").is_file());
            assert!(migrated.join("0123456789abcdef/desktop.json").is_file());
            assert!(!migrated.join("0123456789abcdef/desktop.lock").exists());
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn write_atomic_file_secure_recovers_from_readonly_target_and_remove_clears_readonly() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("cnx_atomic_write_test_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("providers.json");
        std::fs::write(&target, br#"{"v":1}"#).unwrap();
        let mut perms = std::fs::metadata(&target).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&target, perms).unwrap();

        super::write_atomic_file_secure(&target, br#"{"v":2}"#, true).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r#"{"v":2}"#);

        let mut perms2 = std::fs::metadata(&target).unwrap().permissions();
        perms2.set_readonly(true);
        std::fs::set_permissions(&target, perms2).unwrap();
        super::remove_file_clearing_readonly(&target).unwrap();
        assert!(!target.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn workspace_subdir_with_only_lock_is_probed_and_migrated_cleanly() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("cnx_lock_only_subdir_{nanos}"));
        let primary = base.join("primary");
        let fallback_parent = base.join("localappdata");
        let poisoned_sub = primary.join("a530c399c9109bce");
        std::fs::create_dir_all(&poisoned_sub).unwrap();
        // No desktop.json exists here, only an elevated-run residual desktop.lock.
        std::fs::write(poisoned_sub.join("desktop.lock"), b"").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&poisoned_sub, std::fs::Permissions::from_mode(0o555))
                .unwrap();
            assert!(!super::is_workspace_state_dir_writable(&poisoned_sub));
            let chosen = super::ensure_writable_managed_data_dir(
                primary.clone(),
                Some(fallback_parent.clone()),
            );
            std::fs::set_permissions(&poisoned_sub, std::fs::Permissions::from_mode(0o755))
                .unwrap();
            assert_eq!(chosen, fallback_parent.join("codex-native"));
        }

        let dst_ws = fallback_parent.join("codex-native/a530c399c9109bce");
        std::fs::write(
            poisoned_sub.join("desktop.json"),
            br#"{"store_revision":3}"#,
        )
        .unwrap();
        assert!(super::migrate_workspace_state_dir(&poisoned_sub, &dst_ws));
        assert!(dst_ws.join("desktop.json").is_file());
        assert!(!dst_ws.join("desktop.lock").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn unwritable_sessions_subdir_triggers_fallback_migration() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("cnx_sessions_subdir_{nanos}"));
        let primary = base.join("primary");
        let ws_sub = primary.join("b13556def555ae57");
        let sessions_dir = ws_sub.join("sessions");
        std::fs::create_dir_all(&sessions_dir).unwrap();
        std::fs::write(ws_sub.join("desktop.json"), br#"{"store_revision":1}"#).unwrap();
        std::fs::write(
            sessions_dir.join("5ef17893d92c523e.json"),
            br#"{"id":"s1"}"#,
        )
        .unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fallback_parent = base.join("localappdata");
            std::fs::set_permissions(&sessions_dir, std::fs::Permissions::from_mode(0o555))
                .unwrap();
            assert!(!super::is_workspace_state_dir_writable(&ws_sub));
            let chosen = super::ensure_writable_managed_data_dir(
                primary.clone(),
                Some(fallback_parent.clone()),
            );
            std::fs::set_permissions(&sessions_dir, std::fs::Permissions::from_mode(0o755))
                .unwrap();
            assert_eq!(chosen, fallback_parent.join("codex-native"));
            assert!(chosen
                .join("b13556def555ae57/sessions/5ef17893d92c523e.json")
                .is_file());
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn multi_tier_fallback_skips_unwritable_first_tier_and_migrates_history() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("cnx_multitier_fb_{nanos}"));
        let primary = base.join("primary");
        let tier1_parent = base.join("localappdata");
        let tier1_root = tier1_parent.join("codex-native");
        let tier2_parent = base.join("locallow");
        let ws_sub = primary.join("c224c53bad607ffb");
        std::fs::create_dir_all(&ws_sub).unwrap();
        std::fs::create_dir_all(&tier1_root).unwrap();
        std::fs::write(ws_sub.join("desktop.json"), br#"{"store_revision":9}"#).unwrap();

        std::fs::set_permissions(&ws_sub, std::fs::Permissions::from_mode(0o555)).unwrap();
        std::fs::set_permissions(&tier1_root, std::fs::Permissions::from_mode(0o555)).unwrap();

        let chosen = super::ensure_writable_managed_data_dir_candidates(
            primary.clone(),
            &[tier1_parent.clone(), tier2_parent.clone()],
        );

        std::fs::set_permissions(&ws_sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&tier1_root, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(chosen, tier2_parent.join("codex-native"));
        assert!(chosen.join("c224c53bad607ffb/desktop.json").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }
}
