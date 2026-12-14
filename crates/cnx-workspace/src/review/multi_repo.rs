use super::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Produces deterministic, non-colliding `(label, root_path)` entries for attached secondary roots.
pub fn labeled_extra_roots(primary: &Path, extra_roots: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let primary_canon = std::fs::canonicalize(primary).unwrap_or_else(|_| primary.to_path_buf());
    let mut seen_paths = HashSet::new();
    seen_paths.insert(primary_canon);

    let mut used_labels: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for root in extra_roots {
        if !root.is_dir() {
            continue;
        }
        let canon = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if !seen_paths.insert(canon.clone()) {
            continue;
        }
        let raw_name = canon
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("repo")
            .replace(['[', ']'], "_");
        let seq = used_labels.entry(raw_name.clone()).or_insert(0);
        *seq += 1;
        let label = if *seq == 1 {
            raw_name
        } else {
            format!("{raw_name}#{}", *seq)
        };
        out.push((label, canon));
    }
    out
}

pub fn format_secondary_repo_path(label: &str, rel_path: &str) -> String {
    format!("[{label}] {rel_path}")
}

/// Parses a unified multi-repo display path (`"[repo] src/lib.rs"` or `"src/lib.rs"`)
/// into `(target_repo_root, repo_relative_path)`.
pub fn resolve_multi_repo_target(
    primary: &Path,
    extra_roots: &[PathBuf],
    display_path: &str,
) -> (PathBuf, String) {
    if let Some(rest) = display_path.strip_prefix('[') {
        if let Some((label, inner)) = rest.split_once("] ") {
            for (extra_label, extra_path) in labeled_extra_roots(primary, extra_roots) {
                if extra_label == label {
                    return (extra_path, inner.to_string());
                }
            }
        }
    }
    (primary.to_path_buf(), display_path.to_string())
}

/// Validates and normalizes `file` against either `primary` or any attached `extra_roots`,
/// returning the unified multi-repo display path (`"path"` for primary, `"[repo] path"` for secondary).
pub fn multi_repo_relative_path(
    primary: &Path,
    extra_roots: &[PathBuf],
    file: &str,
) -> Option<String> {
    if let Some(rest) = file.strip_prefix('[') {
        if let Some((label, inner)) = rest.split_once("] ") {
            for (extra_label, extra_path) in labeled_extra_roots(primary, extra_roots) {
                if extra_label == label {
                    let clean = workspace_relative_path(&extra_path, inner)?;
                    return Some(format_secondary_repo_path(&extra_label, &clean));
                }
            }
        }
    }
    if let Some(rel) = workspace_relative_path(primary, file) {
        return Some(rel);
    }
    for (extra_label, extra_path) in labeled_extra_roots(primary, extra_roots) {
        if let Some(rel) = workspace_relative_path(&extra_path, file) {
            return Some(format_secondary_repo_path(&extra_label, &rel));
        }
    }
    None
}

/// Aggregates Git changes, conflicts, `+A -D` totals, and selected-file unified diff across
/// `primary` and any Git repositories in `extra_roots` (silently skipping non-Git folders).
pub async fn snapshot_multi_roots_with_options_and_context(
    primary: &Path,
    extra_roots: &[PathBuf],
    mode: ReviewMode,
    selected: Option<String>,
    custom_base: Option<&str>,
    ignore_whitespace: bool,
    context_lines: usize,
) -> Result<ReviewSnapshot> {
    let extras = labeled_extra_roots(primary, extra_roots);
    if extras.is_empty() {
        return snapshot_with_options_and_context(
            primary,
            mode,
            selected,
            custom_base,
            ignore_whitespace,
            context_lines,
        )
        .await;
    }

    let mut targeted_extra: Option<(String, String)> = None;
    let mut primary_selected: Option<String> = None;
    if let Some(ref sel) = selected {
        if let Some(rest) = sel.strip_prefix('[') {
            if let Some((lbl, inner)) = rest.split_once("] ") {
                if extras.iter().any(|(el, _)| el == lbl) {
                    targeted_extra = Some((lbl.to_string(), inner.to_string()));
                } else {
                    primary_selected = Some(sel.clone());
                }
            } else {
                primary_selected = Some(sel.clone());
            }
        } else {
            primary_selected = Some(sel.clone());
        }
    }

    let primary_res = snapshot_with_options_and_context(
        primary,
        mode,
        primary_selected.clone(),
        custom_base,
        ignore_whitespace,
        context_lines,
    )
    .await;

    let mut combined_files: Vec<String> = Vec::new();
    let mut combined_conflicts: Vec<String> = Vec::new();
    let mut combined_hunks: HashMap<String, Vec<ConflictHunk>> = HashMap::new();
    let mut total_additions = 0usize;
    let mut total_deletions = 0usize;
    let mut selected_out: Option<String> = None;
    let mut diff_out = String::new();
    let mut any_repo_succeeded = false;
    let mut primary_err = None;

    match primary_res {
        Ok(psnap) => {
            any_repo_succeeded = true;
            total_additions += psnap.total_additions;
            total_deletions += psnap.total_deletions;
            if targeted_extra.is_none() {
                selected_out = psnap.selected.clone();
                diff_out = psnap.diff;
            }
            combined_files.extend(psnap.files);
            combined_conflicts.extend(psnap.conflicts);
            combined_hunks.extend(psnap.conflict_hunks);
        }
        Err(err) => {
            primary_err = Some(err);
        }
    }

    for (label, root_path) in &extras {
        let extra_sel = targeted_extra
            .as_ref()
            .filter(|(t_lbl, _)| t_lbl == label)
            .map(|(_, inner)| inner.clone());
        let Ok(esnap) = snapshot_with_options_and_context(
            root_path,
            mode,
            extra_sel.clone(),
            custom_base,
            ignore_whitespace,
            context_lines,
        )
        .await
        else {
            // Non-Git attached folders (e.g. shared docs / assets) are skipped gracefully.
            continue;
        };
        any_repo_succeeded = true;
        total_additions += esnap.total_additions;
        total_deletions += esnap.total_deletions;

        for f in &esnap.files {
            combined_files.push(format_secondary_repo_path(label, f));
        }
        for c in esnap.conflicts {
            combined_conflicts.push(format_secondary_repo_path(label, &c));
        }
        for (k, v) in esnap.conflict_hunks {
            combined_hunks.insert(format_secondary_repo_path(label, &k), v);
        }

        if extra_sel.is_some() {
            if let Some(actual_sel) = esnap.selected {
                let prefixed = format_secondary_repo_path(label, &actual_sel);
                if esnap.files.contains(&actual_sel) {
                    selected_out = Some(prefixed);
                    diff_out = esnap.diff;
                }
            }
        } else if selected_out.is_none() && targeted_extra.is_none() {
            if let Some(first_extra) = esnap.selected {
                selected_out = Some(format_secondary_repo_path(label, &first_extra));
                diff_out = esnap.diff;
            }
        }
    }

    if !any_repo_succeeded {
        if let Some(err) = primary_err {
            return Err(err);
        }
    }

    // If targeted_extra file vanished (e.g., after staging/discarding), fall back to first available file.
    if selected_out.is_none() && !combined_files.is_empty() {
        let fallback = combined_files[0].clone();
        let (target_root, inner_rel) = resolve_multi_repo_target(primary, extra_roots, &fallback);
        if let Ok(fb_snap) = snapshot_with_options_and_context(
            &target_root,
            mode,
            Some(inner_rel),
            custom_base,
            ignore_whitespace,
            context_lines,
        )
        .await
        {
            diff_out = fb_snap.diff;
        }
        selected_out = Some(fallback);
    }

    Ok(ReviewSnapshot {
        files: combined_files,
        conflicts: combined_conflicts,
        conflict_hunks: combined_hunks,
        selected: selected_out,
        diff: diff_out,
        total_additions,
        total_deletions,
    })
}

/// Scopes `ReviewMode::LastTurn` strictly to the paths touched by the latest assistant turn
/// (matching either primary repo relative paths or secondary `[repo] path` paths).
#[allow(clippy::too_many_arguments)]
pub async fn snapshot_multi_roots_scoped(
    primary: &Path,
    extra_roots: &[PathBuf],
    mode: ReviewMode,
    selected: Option<String>,
    custom_base: Option<&str>,
    ignore_whitespace: bool,
    context_lines: usize,
    last_turn_paths: Option<&[String]>,
) -> Result<ReviewSnapshot> {
    let mut snap = snapshot_multi_roots_with_options_and_context(
        primary,
        extra_roots,
        mode,
        selected.clone(),
        custom_base,
        ignore_whitespace,
        context_lines,
    )
    .await?;

    if mode != ReviewMode::LastTurn {
        return Ok(snap);
    }
    let Some(allowed_raw) = last_turn_paths else {
        return Ok(snap);
    };
    let mut allowed_norm: HashSet<String> = HashSet::with_capacity(allowed_raw.len() * 2);
    for raw in allowed_raw {
        let trimmed = raw.trim().trim_start_matches("./");
        if trimmed.is_empty() {
            continue;
        }
        allowed_norm.insert(trimmed.replace('\\', "/"));
        if let Some(rel) = multi_repo_relative_path(primary, extra_roots, trimmed) {
            allowed_norm.insert(rel);
        }
    }

    snap.files.retain(|f| {
        if allowed_norm.contains(f) {
            return true;
        }
        if let Some((_, inner)) = f.strip_prefix('[').and_then(|r| r.split_once("] ")) {
            return allowed_norm.contains(inner);
        }
        false
    });

    if snap.files.is_empty() {
        snap.selected = None;
        snap.diff.clear();
        snap.total_additions = 0;
        snap.total_deletions = 0;
        return Ok(snap);
    }

    let need_reselect = snap
        .selected
        .as_ref()
        .is_none_or(|sel| !snap.files.contains(sel));
    if need_reselect {
        let next_sel = snap.files[0].clone();
        let (target_root, inner_rel) = resolve_multi_repo_target(primary, extra_roots, &next_sel);
        snap.diff = snapshot_with_options_and_context(
            &target_root,
            ReviewMode::LastTurn,
            Some(inner_rel),
            custom_base,
            ignore_whitespace,
            context_lines,
        )
        .await
        .map(|s| s.diff)
        .unwrap_or_default();
        snap.selected = Some(next_sel);
    }

    // Recompute `+A -D` strictly across the filtered `LastTurn` file list.
    let mut add_sum = 0usize;
    let mut del_sum = 0usize;
    for display_file in &snap.files {
        let (target_root, inner_rel) =
            resolve_multi_repo_target(primary, extra_roots, display_file);
        if let Ok(single) = snapshot_with_options_and_context(
            &target_root,
            ReviewMode::LastTurn,
            Some(inner_rel),
            custom_base,
            ignore_whitespace,
            1,
        )
        .await
        {
            let (a, d) = crate::review::count_unified_diff_lines(&single.diff);
            if a == 0 && d == 0 && !single.diff.is_empty() {
                add_sum += single.diff.lines().count();
            } else {
                add_sum += a;
                del_sum += d;
            }
        }
    }
    snap.total_additions = add_sum;
    snap.total_deletions = del_sum;
    Ok(snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn aggregates_multi_repo_changes_and_skips_non_git_folders() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let primary = tmp.path().join("app-main");
        let secondary = tmp.path().join("shared-sdk");
        let docs_plain = tmp.path().join("design-docs");
        std::fs::create_dir_all(&primary).unwrap();
        std::fs::create_dir_all(&secondary).unwrap();
        std::fs::create_dir_all(&docs_plain).unwrap();
        std::fs::write(docs_plain.join("notes.md"), "hello\n").unwrap();

        for repo in [&primary, &secondary] {
            let status = std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(repo)
                .status()
                .unwrap();
            assert!(status.success());
            std::process::Command::new("git")
                .args(["config", "user.email", "test@example.com"])
                .current_dir(repo)
                .status()
                .unwrap();
            std::process::Command::new("git")
                .args(["config", "user.name", "Test"])
                .current_dir(repo)
                .status()
                .unwrap();
            std::fs::write(repo.join("lib.rs"), "pub fn v() -> i32 { 1 }\n").unwrap();
            std::process::Command::new("git")
                .args(["add", "."])
                .current_dir(repo)
                .status()
                .unwrap();
            std::process::Command::new("git")
                .args(["commit", "-q", "-m", "init"])
                .current_dir(repo)
                .status()
                .unwrap();
        }

        std::fs::write(
            primary.join("lib.rs"),
            "pub fn v() -> i32 { 2 }\npub fn extra() {}\n",
        )
        .unwrap();
        std::fs::write(secondary.join("lib.rs"), "pub fn sdk() -> bool { true }\n").unwrap();

        let extra_roots = vec![secondary.clone(), docs_plain.clone()];
        let snap = snapshot_multi_roots_with_options_and_context(
            &primary,
            &extra_roots,
            ReviewMode::Unstaged,
            Some("[shared-sdk] lib.rs".into()),
            None,
            false,
            3,
        )
        .await
        .expect("multi-repo snapshot");

        assert_eq!(
            snap.files,
            vec!["lib.rs".to_string(), "[shared-sdk] lib.rs".to_string()]
        );
        assert_eq!(snap.selected.as_deref(), Some("[shared-sdk] lib.rs"));
        assert!(snap.diff.contains("pub fn sdk()"));
        assert!(snap.total_additions >= 3);

        let (resolved_root, resolved_rel) =
            resolve_multi_repo_target(&primary, &extra_roots, "[shared-sdk] lib.rs");
        assert_eq!(resolved_root, std::fs::canonicalize(&secondary).unwrap());
        assert_eq!(resolved_rel, "lib.rs");
    }
}
