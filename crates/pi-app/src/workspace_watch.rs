use std::collections::{hash_map::DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

const MAX_WATCH_CACHE_ENTRIES: usize = 64;

fn hash_file_meta(path: &Path, hasher: &mut DefaultHasher) -> Option<(u64, Option<SystemTime>)> {
    let Ok(meta) = std::fs::metadata(path) else {
        return None;
    };
    let len = meta.len();
    let modified = meta.modified().ok();
    path.hash(hasher);
    len.hash(hasher);
    if let Some(mt) = modified {
        mt.duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .hash(hasher);
    }
    Some((len, modified))
}

fn resolve_git_dir(workspace: &Path) -> Option<PathBuf> {
    static GIT_DIR_CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<PathBuf>>>> = OnceLock::new();
    let cache = GIT_DIR_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(workspace) {
            let still_valid = match cached {
                Some(dir) => dir.exists(),
                None => !workspace.join(".git").exists(),
            };
            if still_valid {
                return cached.clone();
            }
        }
    }

    let dot_git = workspace.join(".git");
    let resolved = if dot_git.is_dir() {
        Some(dot_git)
    } else if dot_git.is_file() {
        std::fs::read_to_string(&dot_git)
            .ok()
            .and_then(|raw| {
                raw.trim()
                    .strip_prefix("gitdir:")
                    .map(|s| s.trim().to_string())
            })
            .map(|gitdir| {
                let candidate = PathBuf::from(gitdir);
                if candidate.is_absolute() {
                    candidate
                } else {
                    workspace.join(candidate)
                }
            })
    } else {
        None
    };

    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_WATCH_CACHE_ENTRIES {
            guard.clear();
        }
        guard.insert(workspace.to_path_buf(), resolved.clone());
    }
    resolved
}

type HeadRefCacheMap = HashMap<PathBuf, ((u64, Option<SystemTime>), Option<PathBuf>)>;

fn resolve_git_common_dir(git_dir: &Path) -> PathBuf {
    let commondir_file = git_dir.join("commondir");
    if let Ok(raw) = std::fs::read_to_string(&commondir_file) {
        let rel = raw.trim();
        if !rel.is_empty() {
            let p = PathBuf::from(rel);
            return if p.is_absolute() { p } else { git_dir.join(p) };
        }
    }
    git_dir.to_path_buf()
}

fn resolve_head_ref_path(
    git_dir: &Path,
    head_path: &Path,
    head_stamp: (u64, Option<SystemTime>),
) -> Option<PathBuf> {
    static HEAD_REF_CACHE: OnceLock<Mutex<HeadRefCacheMap>> = OnceLock::new();
    let cache = HEAD_REF_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((cached_stamp, cached_ref)) = guard.get(head_path) {
            if *cached_stamp == head_stamp {
                return cached_ref.clone();
            }
        }
    }
    let common_dir = resolve_git_common_dir(git_dir);
    let resolved = std::fs::read_to_string(head_path)
        .ok()
        .and_then(|head_raw| {
            head_raw
                .trim()
                .strip_prefix("ref:")
                .map(|ref_rel| common_dir.join(ref_rel.trim()))
        });
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_WATCH_CACHE_ENTRIES {
            guard.clear();
        }
        guard.insert(head_path.to_path_buf(), (head_stamp, resolved.clone()));
    }
    resolved
}

/// Computes a lightweight metadata-only fingerprint over `.git` state (`HEAD`, `index`,
/// active branch ref, `packed-refs`) and an optional open preview file without spawning subprocesses.
pub fn compute_workspace_git_fingerprint(workspace: &Path, preview_file: Option<&Path>) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut any = false;

    if let Some(git_dir) = resolve_git_dir(workspace) {
        let common_dir = resolve_git_common_dir(&git_dir);
        let head_path = git_dir.join("HEAD");
        if let Some(head_stamp) = hash_file_meta(&head_path, &mut hasher) {
            any = true;
            if let Some(ref_path) = resolve_head_ref_path(&git_dir, &head_path, head_stamp) {
                any |= hash_file_meta(&ref_path, &mut hasher).is_some();
            }
        }
        any |= hash_file_meta(&git_dir.join("index"), &mut hasher).is_some();
        any |= hash_file_meta(&common_dir.join("packed-refs"), &mut hasher).is_some();
    }

    if let Some(file) = preview_file {
        any |= hash_file_meta(file, &mut hasher).is_some();
    }

    if !any {
        return 0;
    }
    let val = hasher.finish();
    if val == 0 {
        1
    } else {
        val
    }
}

fn hash_rules_dir_meta(rules_dir: &Path, hasher: &mut DefaultHasher) -> bool {
    let Ok(rd) = std::fs::read_dir(rules_dir) else {
        return false;
    };
    let mut paths: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rules"))
        .collect();
    paths.sort();
    let mut any = false;
    for path in paths {
        any |= hash_file_meta(&path, hasher).is_some();
    }
    any
}

/// Computes a lightweight metadata fingerprint over workspace/global Codex configuration
/// (`AGENTS.md`, `AGENTS.override.md`, `CLAUDE.md`, `.codex/config.toml`, `hooks.json`, `*.rules`)
/// so the UI can hot-reload instructions, rules, and hooks automatically on disk edits.
pub fn compute_codex_config_fingerprint(workspace: &Path, codex_home: Option<&Path>) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut any = false;
    for rel in [
        "AGENTS.md",
        "AGENTS.override.md",
        "CLAUDE.md",
        ".codex/config.toml",
        ".codex/hooks.json",
    ] {
        any |= hash_file_meta(&workspace.join(rel), &mut hasher).is_some();
    }
    any |= hash_rules_dir_meta(&workspace.join(".codex").join("rules"), &mut hasher);

    if let Some(home) = codex_home {
        for rel in ["config.toml", "hooks.json"] {
            any |= hash_file_meta(&home.join(rel), &mut hasher).is_some();
        }
        any |= hash_rules_dir_meta(&home.join("rules"), &mut hasher);
    }

    if !any {
        return 0;
    }
    let val = hasher.finish();
    if val == 0 {
        1
    } else {
        val
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_changes_when_watched_file_or_git_head_changes() {
        let dir = tempfile::tempdir().unwrap();
        let git_dir = dir.path().join(".git");
        std::fs::create_dir_all(git_dir.join("refs/heads")).unwrap();
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(git_dir.join("refs/heads/main"), "abc123\n").unwrap();
        let preview = dir.path().join("src.rs");
        std::fs::write(&preview, "fn a() {}").unwrap();

        let fp1 = compute_workspace_git_fingerprint(dir.path(), Some(&preview));
        assert_ne!(fp1, 0);

        std::fs::write(&preview, "fn a() { println!(\"changed\"); }").unwrap();
        let fp2 = compute_workspace_git_fingerprint(dir.path(), Some(&preview));
        assert_ne!(fp1, fp2);

        // Switching HEAD ref invalidates the cached ref_path cleanly
        std::fs::write(git_dir.join("refs/heads/feature-branch"), "def456\n").unwrap();
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/feature-branch\n").unwrap();
        let fp3 = compute_workspace_git_fingerprint(dir.path(), Some(&preview));
        assert_ne!(fp2, fp3);
    }

    #[test]
    fn codex_config_fingerprint_tracks_agents_md_and_rules_edits() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        let home = dir.path().join("codex-home");
        std::fs::create_dir_all(ws.join(".codex/rules")).unwrap();
        std::fs::create_dir_all(home.join("rules")).unwrap();

        assert_eq!(compute_codex_config_fingerprint(&ws, Some(&home)), 0);

        std::fs::write(ws.join("AGENTS.md"), "# Initial instructions\n").unwrap();
        let fp1 = compute_codex_config_fingerprint(&ws, Some(&home));
        assert_ne!(fp1, 0);

        std::fs::write(
            ws.join("AGENTS.md"),
            "# Updated instructions with more details\n",
        )
        .unwrap();
        let fp2 = compute_codex_config_fingerprint(&ws, Some(&home));
        assert_ne!(fp1, fp2);

        std::fs::write(
            home.join("rules/default.rules"),
            "prefix_rule(pattern=[\"git\", \"status\"], decision=\"allow\")\n",
        )
        .unwrap();
        let fp3 = compute_codex_config_fingerprint(&ws, Some(&home));
        assert_ne!(fp2, fp3);
    }

    #[test]
    fn git_fingerprint_tracks_worktree_commondir_and_packed_refs() {
        let dir = tempfile::tempdir().unwrap();
        let common_git = dir.path().join("repo/.git");
        let wt_git = common_git.join("worktrees/wt1");
        let wt_ws = dir.path().join("wt1");
        std::fs::create_dir_all(common_git.join("refs/heads")).unwrap();
        std::fs::create_dir_all(&wt_git).unwrap();
        std::fs::create_dir_all(&wt_ws).unwrap();
        std::fs::write(common_git.join("packed-refs"), "# pack-refs\n").unwrap();
        std::fs::write(wt_git.join("commondir"), "../..\n").unwrap();
        std::fs::write(wt_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(wt_git.join("index"), "idx1").unwrap();
        std::fs::write(
            wt_ws.join(".git"),
            format!("gitdir: {}\n", wt_git.display()),
        )
        .unwrap();

        let fp1 = compute_workspace_git_fingerprint(&wt_ws, None);
        assert_ne!(fp1, 0);
        std::fs::write(
            common_git.join("packed-refs"),
            "# pack-refs\nabc123 refs/heads/main\n",
        )
        .unwrap();
        let fp2 = compute_workspace_git_fingerprint(&wt_ws, None);
        assert_ne!(fp1, fp2);
    }
}
