use anyhow::{Context, Result};
use cnx_tools::tools::WorkspacePath;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

pub const MAX_SNAPSHOT_BYTES: usize = 2 * 1024 * 1024;
const MAX_LCS_CELLS: usize = 250_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileBaseline {
    pub path: String,
    pub existed: bool,
    pub content: Option<String>,
    pub sha256_before: Option<String>,
    pub sha256_after: Option<String>,
    pub skipped_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnRewindRecord {
    pub turn_id: String,
    pub files: Vec<FileBaseline>,
    #[serde(default)]
    pub rewound: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffCounts {
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RewindOutcome {
    Restored {
        restored_files: Vec<String>,
        removed_files: Vec<String>,
    },
    Conflict {
        modified_externally: Vec<String>,
    },
    Unrewoundable {
        reasons: Vec<String>,
    },
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn compute_line_diff_counts(before: &str, after: &str) -> DiffCounts {
    if before == after {
        return DiffCounts {
            additions: 0,
            deletions: 0,
        };
    }
    let before_lines: Vec<&str> = before.lines().collect();
    let after_lines: Vec<&str> = after.lines().collect();

    let mut prefix = 0usize;
    let min_len = before_lines.len().min(after_lines.len());
    while prefix < min_len && before_lines[prefix] == after_lines[prefix] {
        prefix += 1;
    }

    let mut b_end = before_lines.len();
    let mut a_end = after_lines.len();
    while b_end > prefix && a_end > prefix && before_lines[b_end - 1] == after_lines[a_end - 1] {
        b_end -= 1;
        a_end -= 1;
    }

    let b_mid = &before_lines[prefix..b_end];
    let a_mid = &after_lines[prefix..a_end];
    if b_mid.is_empty() || a_mid.is_empty() {
        return DiffCounts {
            additions: a_mid.len(),
            deletions: b_mid.len(),
        };
    }

    let lcs_len = if b_mid.len().saturating_mul(a_mid.len()) <= MAX_LCS_CELLS {
        lcs_length(b_mid, a_mid)
    } else {
        multiset_overlap_count(b_mid, a_mid)
    };

    DiffCounts {
        additions: a_mid.len().saturating_sub(lcs_len),
        deletions: b_mid.len().saturating_sub(lcs_len),
    }
}

fn lcs_length(left: &[&str], right: &[&str]) -> usize {
    let mut prev = vec![0usize; right.len() + 1];
    let mut curr = vec![0usize; right.len() + 1];
    for &l in left {
        for (j, &r) in right.iter().enumerate() {
            curr[j + 1] = if l == r {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
        curr.fill(0);
    }
    prev[right.len()]
}

fn multiset_overlap_count(left: &[&str], right: &[&str]) -> usize {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for &line in left {
        *counts.entry(line).or_insert(0) += 1;
    }
    let mut overlap = 0usize;
    for &line in right {
        if let Some(count) = counts.get_mut(line) {
            if *count > 0 {
                *count -= 1;
                overlap += 1;
            }
        }
    }
    overlap
}

pub fn capture_file_baseline(workspace_dir: &Path, raw_path: &str) -> Result<FileBaseline> {
    let resolved = WorkspacePath::new(workspace_dir).for_write(raw_path)?;
    let meta = match fs::symlink_metadata(&resolved) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(FileBaseline {
                path: raw_path.to_string(),
                existed: false,
                content: None,
                sha256_before: None,
                sha256_after: None,
                skipped_reason: None,
            });
        }
        Err(err) => {
            return Err(err).with_context(|| format!("Failed to inspect {}", resolved.display()));
        }
    };

    if !meta.is_file() {
        return Ok(FileBaseline {
            path: raw_path.to_string(),
            existed: true,
            content: None,
            sha256_before: None,
            sha256_after: None,
            skipped_reason: Some(format!("{raw_path}: not a regular file")),
        });
    }

    if meta.len() > MAX_SNAPSHOT_BYTES as u64 {
        return Ok(FileBaseline {
            path: raw_path.to_string(),
            existed: true,
            content: None,
            sha256_before: None,
            sha256_after: None,
            skipped_reason: Some(format!("{raw_path}: exceeds 2 MiB snapshot limit")),
        });
    }

    let bytes = fs::read(&resolved)
        .with_context(|| format!("Failed to read baseline {}", resolved.display()))?;
    let sha = sha256_hex(&bytes);
    match String::from_utf8(bytes) {
        Ok(text) => Ok(FileBaseline {
            path: raw_path.to_string(),
            existed: true,
            content: Some(text),
            sha256_before: Some(sha),
            sha256_after: None,
            skipped_reason: None,
        }),
        Err(_) => Ok(FileBaseline {
            path: raw_path.to_string(),
            existed: true,
            content: None,
            sha256_before: Some(sha),
            sha256_after: None,
            skipped_reason: Some(format!("{raw_path}: non-UTF-8 binary file")),
        }),
    }
}

pub fn record_after_state(
    workspace_dir: &Path,
    baseline: &mut FileBaseline,
) -> Result<Option<DiffCounts>> {
    let resolved = WorkspacePath::new(workspace_dir).existing(&baseline.path)?;
    let meta = fs::metadata(&resolved)
        .with_context(|| format!("Failed to inspect {}", resolved.display()))?;
    if meta.len() > MAX_SNAPSHOT_BYTES as u64 {
        baseline.skipped_reason = Some(format!("{}: exceeds 2 MiB snapshot limit", baseline.path));
        return Ok(None);
    }
    let bytes =
        fs::read(&resolved).with_context(|| format!("Failed to read {}", resolved.display()))?;
    baseline.sha256_after = Some(sha256_hex(&bytes));
    if baseline.skipped_reason.is_some() {
        return Ok(None);
    }
    let Ok(after_text) = String::from_utf8(bytes) else {
        baseline.skipped_reason = Some(format!("{}: non-UTF-8 binary file", baseline.path));
        return Ok(None);
    };
    let before_text = baseline.content.as_deref().unwrap_or("");
    Ok(Some(compute_line_diff_counts(before_text, &after_text)))
}

fn read_bytes_bounded(path: &Path, max_bytes: usize) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > max_bytes as u64 {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    (&mut file)
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() <= max_bytes).then_some(buf)
}

pub fn rewind_turn(
    workspace_dir: &Path,
    record: &TurnRewindRecord,
    force: bool,
) -> Result<RewindOutcome> {
    if record.files.is_empty() {
        return Ok(RewindOutcome::Unrewoundable {
            reasons: vec!["No file baselines recorded for this turn".into()],
        });
    }

    let reasons: Vec<String> = record
        .files
        .iter()
        .filter_map(|entry| entry.skipped_reason.clone())
        .collect();
    if !reasons.is_empty() {
        return Ok(RewindOutcome::Unrewoundable { reasons });
    }

    let workspace = WorkspacePath::new(workspace_dir);
    let mut resolved_targets = Vec::with_capacity(record.files.len());
    for entry in &record.files {
        resolved_targets.push((entry, workspace.for_write(&entry.path)?));
    }

    if !force {
        let mut modified_externally = Vec::new();
        for (entry, resolved) in &resolved_targets {
            if let Some(expected_hash) = &entry.sha256_after {
                let current_hash =
                    read_bytes_bounded(resolved, 8 * 1024 * 1024).map(|bytes| sha256_hex(&bytes));
                if current_hash.as_deref() != Some(expected_hash.as_str()) {
                    modified_externally.push(entry.path.clone());
                }
            }
        }
        if !modified_externally.is_empty() {
            return Ok(RewindOutcome::Conflict {
                modified_externally,
            });
        }
    }

    let mut restored_files = Vec::new();
    let mut removed_files = Vec::new();
    for (entry, resolved) in resolved_targets {
        if entry.existed {
            if let Some(parent) = resolved.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&resolved, entry.content.as_deref().unwrap_or(""))
                .with_context(|| format!("Failed to restore {}", resolved.display()))?;
            restored_files.push(entry.path.clone());
        } else {
            match fs::remove_file(&resolved) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(err)
                        .with_context(|| format!("Failed to remove {}", resolved.display()));
                }
            }
            removed_files.push(entry.path.clone());
        }
    }

    Ok(RewindOutcome::Restored {
        restored_files,
        removed_files,
    })
}

pub fn rewind_single_file(
    workspace_dir: &Path,
    record: &TurnRewindRecord,
    rel_path: &str,
    force: bool,
) -> Result<RewindOutcome> {
    let subset: Vec<FileBaseline> = record
        .files
        .iter()
        .filter(|f| f.path == rel_path)
        .cloned()
        .collect();
    if subset.is_empty() {
        return Ok(RewindOutcome::Unrewoundable {
            reasons: vec![format!("{rel_path}: not recorded in turn checkpoint")],
        });
    }
    let single_record = TurnRewindRecord {
        turn_id: record.turn_id.clone(),
        files: subset,
        rewound: false,
    };
    rewind_turn(workspace_dir, &single_record, force)
}

pub fn preview_file_checkpoint_diff(workspace_dir: &Path, baseline: &FileBaseline) -> String {
    let before = baseline.content.as_deref().unwrap_or("");
    let current = WorkspacePath::new(workspace_dir)
        .for_write(&baseline.path)
        .ok()
        .and_then(|p| read_bytes_bounded(&p, 8 * 1024 * 1024))
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();
    if before == current {
        return format!("(no changes since baseline for {})", baseline.path);
    }
    let mut out = format!(
        "--- {} (before turn)\n+++ {} (current)\n",
        baseline.path, baseline.path
    );
    let b_lines: Vec<&str> = before.lines().collect();
    let c_lines: Vec<&str> = current.lines().collect();
    let max_len = b_lines.len().max(c_lines.len()).min(240);
    for idx in 0..max_len {
        match (b_lines.get(idx), c_lines.get(idx)) {
            (Some(b), Some(c)) if b == c => out.push_str(&format!(" {b}\n")),
            (b_opt, c_opt) => {
                if let Some(b) = b_opt {
                    out.push_str(&format!("-{b}\n"));
                }
                if let Some(c) = c_opt {
                    out.push_str(&format!("+{c}\n"));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn line_diff_counts_measure_additions_and_deletions() {
        let counts = compute_line_diff_counts("a\nb\nc\n", "a\nx\ny\nc\n");
        assert_eq!(
            counts,
            DiffCounts {
                additions: 2,
                deletions: 1
            }
        );
        assert_eq!(
            compute_line_diff_counts("", "one\ntwo\n"),
            DiffCounts {
                additions: 2,
                deletions: 0
            }
        );
        assert_eq!(
            compute_line_diff_counts("same\nline", "same\nline"),
            DiffCounts {
                additions: 0,
                deletions: 0
            }
        );
    }

    #[test]
    fn capture_record_and_rewind_handles_created_edited_and_conflicted_files() {
        let ws = tempdir().unwrap();
        let existing_path = ws.path().join("src/lib.rs");
        fs::create_dir_all(existing_path.parent().unwrap()).unwrap();
        fs::write(&existing_path, "fn old() {}\n").unwrap();

        let mut base_existing = capture_file_baseline(ws.path(), "src/lib.rs").unwrap();
        let mut base_created = capture_file_baseline(ws.path(), "src/new.rs").unwrap();
        assert!(base_existing.existed);
        assert!(!base_created.existed);

        // Simulate tool edits during the turn.
        fs::write(&existing_path, "fn old() {}\nfn added() {}\n").unwrap();
        fs::write(ws.path().join("src/new.rs"), "pub fn created() {}\n").unwrap();

        let diff_existing = record_after_state(ws.path(), &mut base_existing)
            .unwrap()
            .unwrap();
        let diff_created = record_after_state(ws.path(), &mut base_created)
            .unwrap()
            .unwrap();
        assert_eq!(
            diff_existing,
            DiffCounts {
                additions: 1,
                deletions: 0
            }
        );
        assert_eq!(
            diff_created,
            DiffCounts {
                additions: 1,
                deletions: 0
            }
        );

        let record = TurnRewindRecord {
            turn_id: "turn-1".into(),
            files: vec![base_existing, base_created],
            rewound: false,
        };

        // External edit triggers conflict without modifying disk.
        fs::write(&existing_path, "fn modified_externally() {}\n").unwrap();
        let conflict = rewind_turn(ws.path(), &record, false).unwrap();
        assert_eq!(
            conflict,
            RewindOutcome::Conflict {
                modified_externally: vec!["src/lib.rs".into()]
            }
        );
        assert!(ws.path().join("src/new.rs").exists());

        // Force rewind restores original and removes created file.
        let restored = rewind_turn(ws.path(), &record, true).unwrap();
        assert_eq!(
            restored,
            RewindOutcome::Restored {
                restored_files: vec!["src/lib.rs".into()],
                removed_files: vec!["src/new.rs".into()],
            }
        );
        assert_eq!(fs::read_to_string(&existing_path).unwrap(), "fn old() {}\n");
        assert!(!ws.path().join("src/new.rs").exists());
    }

    #[test]
    fn rejects_workspace_traversal_in_baseline_and_rewind() {
        let ws = tempdir().unwrap();
        assert!(capture_file_baseline(ws.path(), "../outside.txt").is_err());
    }

    #[test]
    fn single_file_rewind_leaves_other_files_untouched() {
        let ws = tempdir().unwrap();
        fs::write(ws.path().join("a.txt"), "before-a\n").unwrap();
        fs::write(ws.path().join("b.txt"), "before-b\n").unwrap();

        let mut ba = capture_file_baseline(ws.path(), "a.txt").unwrap();
        let mut bb = capture_file_baseline(ws.path(), "b.txt").unwrap();
        fs::write(ws.path().join("a.txt"), "after-a\n").unwrap();
        fs::write(ws.path().join("b.txt"), "after-b\n").unwrap();
        record_after_state(ws.path(), &mut ba).unwrap();
        record_after_state(ws.path(), &mut bb).unwrap();

        let record = TurnRewindRecord {
            turn_id: "t-single".into(),
            files: vec![ba.clone(), bb],
            rewound: false,
        };
        assert!(preview_file_checkpoint_diff(ws.path(), &ba).contains("-before-a"));
        let res = rewind_single_file(ws.path(), &record, "a.txt", false).unwrap();
        assert!(matches!(res, RewindOutcome::Restored { .. }));
        assert_eq!(
            fs::read_to_string(ws.path().join("a.txt")).unwrap(),
            "before-a\n"
        );
        assert_eq!(
            fs::read_to_string(ws.path().join("b.txt")).unwrap(),
            "after-b\n"
        );
    }
}
