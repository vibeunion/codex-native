use std::fs;
use std::path::{Path, PathBuf};

pub fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

pub fn default_managed_data_dir() -> Option<PathBuf> {
    resolve_managed_data_dir(
        std::env::var_os("APP_STATE_DIR")
            .or_else(|| std::env::var_os("CODEX_NATIVE_STATE_DIR"))
            .map(PathBuf::from),
        user_home_dir(),
    )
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
        .map(|home| home.join(".local/share/codex-native"))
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
}
