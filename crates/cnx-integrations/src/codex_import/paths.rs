use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::{hash_map::DefaultHasher, HashSet},
    fs,
    hash::{Hash, Hasher},
    path::{Component, Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

pub fn default_codex_home() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("CODEX_HOME") {
        let path = PathBuf::from(explicit);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .map(|home| home.join(".codex"))
}

fn looks_like_codex_home(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    if dir.join("config.toml").is_file()
        || dir.join("auth.json").is_file()
        || dir.join("sessions").is_dir()
        || dir.join("archived_sessions").is_dir()
    {
        return true;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if (name.starts_with("state_") || name.starts_with("thread_history_"))
                    && name.ends_with(".sqlite")
                {
                    return true;
                }
            }
        }
    }
    false
}

pub fn discover_candidate_codex_homes_from(
    codex_home_env: Option<PathBuf>,
    home_dir: Option<PathBuf>,
    app_support_dirs: &[PathBuf],
) -> Vec<PathBuf> {
    let mut raw_candidates = Vec::new();
    if let Some(explicit) = codex_home_env.filter(|p| !p.as_os_str().is_empty()) {
        raw_candidates.push(explicit);
    }
    if let Some(home) = home_dir.filter(|p| !p.as_os_str().is_empty()) {
        let default_home = home.join(".codex");
        raw_candidates.push(default_home.clone());
        let profiles_dir = default_home.join("profiles");
        if let Ok(entries) = fs::read_dir(&profiles_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    raw_candidates.push(p);
                }
            }
        }
        if let Ok(entries) = fs::read_dir(&home) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name_str) = name.to_str() else {
                    continue;
                };
                if name_str.starts_with(".codex-")
                    && !name_str.contains("session-delete")
                    && !name_str.contains("trash")
                    && entry.path().is_dir()
                {
                    raw_candidates.push(entry.path());
                }
            }
        }
    }
    for dir in app_support_dirs {
        raw_candidates.push(dir.clone());
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for candidate in raw_candidates {
        if !looks_like_codex_home(&candidate) {
            continue;
        }
        let key = normalize_project_key(&candidate);
        if seen.insert(key) {
            out.push(candidate);
        }
    }
    out
}

pub fn discover_candidate_codex_homes() -> Vec<PathBuf> {
    let codex_home_env = std::env::var_os("CODEX_HOME").map(PathBuf::from);
    let home_dir = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "windows")),
        allow(unused_mut)
    )]
    let mut app_support = Vec::new();
    if let Some(ref home) = home_dir {
        #[cfg(target_os = "macos")]
        {
            let support = home.join("Library/Application Support");
            app_support.push(support.join("Codex"));
            app_support.push(support.join("com.openai.codex"));
        }
        #[cfg(target_os = "windows")]
        {
            let _ = home;
            if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
                app_support.push(appdata.join("Codex"));
            }
            if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
                app_support.push(local.join("Codex"));
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = home;
        }
    }
    discover_candidate_codex_homes_from(codex_home_env, home_dir, &app_support)
}

pub fn find_moved_sibling_workspace(codex_root: &Path, workspace_parent: &Path) -> Option<PathBuf> {
    if codex_root.is_dir() {
        return None;
    }
    let name = codex_root.file_name()?.to_str()?;
    if name.trim().is_empty() {
        return None;
    }
    let candidate = workspace_parent.join(name);
    candidate.is_dir().then_some(candidate)
}

fn hash_path_metadata(path: &Path, hasher: &mut DefaultHasher) {
    if let Ok(meta) = fs::metadata(path) {
        path.hash(hasher);
        meta.len().hash(hasher);
        if let Ok(modified) = meta.modified() {
            if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                dur.as_nanos().hash(hasher);
            }
        }
    }
}

fn sqlite_sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// Fast metadata-only fingerprint of `~/.codex` state files (zero SQLite locks).
pub fn codex_home_fingerprint(codex_home: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    for prefix in ["state", "thread_history"] {
        if let Some(db) = find_latest_versioned_sqlite(codex_home, prefix) {
            hash_path_metadata(&db, &mut hasher);
            hash_path_metadata(&sqlite_sidecar_path(&db, "-wal"), &mut hasher);
            hash_path_metadata(&sqlite_sidecar_path(&db, "-shm"), &mut hasher);
        }
    }
    hash_path_metadata(&codex_home.join("session_index.jsonl"), &mut hasher);
    hash_path_metadata(&codex_home.join("sessions"), &mut hasher);
    hash_path_metadata(&codex_home.join("archived_sessions"), &mut hasher);
    hasher.finish()
}

pub fn normalize_project_key(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !clean.pop() {
                    clean.push(component.as_os_str());
                }
            }
            other => clean.push(other.as_os_str()),
        }
    }
    clean
}

pub(super) fn find_latest_versioned_sqlite(codex_home: &Path, prefix: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(codex_home).ok()?;
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(rest) = name.strip_prefix(&format!("{prefix}_")) else {
            continue;
        };
        let Some(version_str) = rest.strip_suffix(".sqlite") else {
            continue;
        };
        if version_str.is_empty() || !version_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(version) = version_str.parse::<u64>() {
            if best.as_ref().is_none_or(|(prev, _)| version > *prev) {
                best = Some((version, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

pub(super) fn open_sqlite_readonly(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if let Ok(conn) = Connection::open_with_flags(path, flags) {
        let _ = conn.busy_timeout(Duration::from_secs(2));
        if conn.query_row("SELECT 1", [], |_| Ok(())).is_ok() {
            return Ok(conn);
        }
    }

    let abs = path
        .canonicalize()
        .unwrap_or_else(|_| normalize_project_key(path));
    let mut url = url::Url::from_file_path(&abs).map_err(|()| {
        anyhow::anyhow!("Cannot convert SQLite path to file URI: {}", abs.display())
    })?;
    url.set_query(Some("mode=ro&immutable=1"));
    let conn = Connection::open_with_flags(
        url.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| {
        format!(
            "Failed to open SQLite database read-only: {}",
            path.display()
        )
    })?;
    conn.query_row("SELECT 1", [], |_| Ok(()))
        .with_context(|| format!("Failed to query SQLite database: {}", path.display()))?;
    Ok(conn)
}

pub(super) fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info({table})");
    if let Ok(mut stmt) = conn.prepare(&sql) {
        if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) {
            for col in rows.flatten() {
                cols.insert(col);
            }
        }
    }
    cols
}

pub(super) fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
        [table],
        |_| Ok(()),
    )
    .is_ok()
}

pub(super) fn project_display_name(path: &Path) -> String {
    path.file_name()
        .filter(|name| !name.is_empty())
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
