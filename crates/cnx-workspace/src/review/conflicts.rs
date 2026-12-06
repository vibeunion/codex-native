use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConflictSection {
    Ours,
    Base,
    Theirs,
}

pub fn parse_conflict_hunks(content: &str) -> Vec<ConflictHunk> {
    let mut hunks = Vec::new();
    let lines: Vec<&str> = content.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        if lines[i].starts_with("<<<<<<<") {
            let mut ours = Vec::new();
            let mut theirs = Vec::new();
            let mut section = ConflictSection::Ours;
            i += 1;
            while i < lines.len() && !lines[i].starts_with(">>>>>>>") {
                if lines[i].starts_with("|||||||") && section == ConflictSection::Ours {
                    section = ConflictSection::Base;
                } else if lines[i].starts_with("=======")
                    && matches!(section, ConflictSection::Ours | ConflictSection::Base)
                {
                    section = ConflictSection::Theirs;
                } else {
                    match section {
                        ConflictSection::Ours => ours.push(lines[i]),
                        ConflictSection::Base => {}
                        ConflictSection::Theirs => theirs.push(lines[i]),
                    }
                }
                i += 1;
            }
            hunks.push(ConflictHunk {
                ours: ours.join("\n"),
                theirs: theirs.join("\n"),
            });
        }
        i += 1;
    }
    hunks
}

pub fn resolve_conflict_in_text(content: &str, take_ours: bool) -> String {
    let mut out = Vec::new();
    // 0 = normal, 1 = ours, 2 = base (diff3/zdiff3 ancestor, always skipped), 3 = theirs
    let mut state = 0u8;
    for line in content.lines() {
        if line.starts_with("<<<<<<<") {
            state = 1;
        } else if line.starts_with("|||||||") && state == 1 {
            state = 2;
        } else if line.starts_with("=======") && (state == 1 || state == 2) {
            state = 3;
        } else if line.starts_with(">>>>>>>") && state != 0 {
            state = 0;
        } else if state == 0 || (state == 1 && take_ours) || (state == 3 && !take_ours) {
            out.push(line);
        }
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

pub async fn list_conflicted_files(workspace: &Path) -> Vec<String> {
    let Ok(bytes) = git(workspace, &["diff", "--name-only", "--diff-filter=U", "-z"]).await else {
        return Vec::new();
    };
    bytes
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

const MAX_CONFLICT_FILE_BYTES: u64 = 8 * 1024 * 1024;

async fn read_conflict_file_bounded(
    workspace: &Path,
    rel_path: &str,
) -> Result<(String, std::path::PathBuf, String)> {
    let safe_rel =
        workspace_relative_path(workspace, rel_path).context("Invalid workspace file path")?;
    let ws_canon = tokio::fs::canonicalize(workspace).await?;
    let full = tokio::fs::canonicalize(ws_canon.join(&safe_rel)).await?;
    anyhow::ensure!(
        full.starts_with(&ws_canon),
        "Conflict file escapes workspace"
    );
    let meta = tokio::fs::metadata(&full).await?;
    anyhow::ensure!(
        meta.len() <= MAX_CONFLICT_FILE_BYTES,
        "Conflict file exceeds 8 MiB limit"
    );
    let raw = tokio::fs::read_to_string(&full).await?;
    Ok((safe_rel, full, raw))
}

pub async fn resolve_file_conflicts(
    workspace: &Path,
    rel_path: &str,
    take_ours: bool,
) -> Result<()> {
    let (safe_rel, full, raw) = read_conflict_file_bounded(workspace, rel_path).await?;
    let resolved = resolve_conflict_in_text(&raw, take_ours);
    tokio::fs::write(&full, resolved).await?;
    let _ = git(workspace, &["add", "--", &safe_rel]).await?;
    Ok(())
}

pub fn resolve_single_conflict_hunk(
    content: &str,
    hunk_index: usize,
    choice: ConflictResolutionChoice,
) -> String {
    let mut out = Vec::new();
    let lines: Vec<&str> = content.lines().collect();
    let mut i = 0usize;
    let mut seen_hunks = 0usize;
    while i < lines.len() {
        if lines[i].starts_with("<<<<<<<") {
            let start = i;
            let mut ours = Vec::new();
            let mut theirs = Vec::new();
            let mut section = ConflictSection::Ours;
            i += 1;
            while i < lines.len() && !lines[i].starts_with(">>>>>>>") {
                if lines[i].starts_with("|||||||") && section == ConflictSection::Ours {
                    section = ConflictSection::Base;
                } else if lines[i].starts_with("=======")
                    && matches!(section, ConflictSection::Ours | ConflictSection::Base)
                {
                    section = ConflictSection::Theirs;
                } else {
                    match section {
                        ConflictSection::Ours => ours.push(lines[i]),
                        ConflictSection::Base => {}
                        ConflictSection::Theirs => theirs.push(lines[i]),
                    }
                }
                i += 1;
            }
            if seen_hunks == hunk_index {
                match choice {
                    ConflictResolutionChoice::Ours => out.extend(ours),
                    ConflictResolutionChoice::Theirs => out.extend(theirs),
                    ConflictResolutionChoice::Both => {
                        out.extend(ours);
                        out.extend(theirs);
                    }
                }
            } else {
                let end = i.min(lines.len().saturating_sub(1));
                out.extend_from_slice(&lines[start..=end]);
            }
            seen_hunks += 1;
        } else {
            out.push(lines[i]);
        }
        i += 1;
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

pub async fn resolve_file_conflict_hunk(
    workspace: &Path,
    rel_path: &str,
    hunk_index: usize,
    choice: ConflictResolutionChoice,
) -> Result<usize> {
    let (safe_rel, full, raw) = read_conflict_file_bounded(workspace, rel_path).await?;
    let resolved = resolve_single_conflict_hunk(&raw, hunk_index, choice);
    let remaining = parse_conflict_hunks(&resolved).len();
    tokio::fs::write(&full, &resolved).await?;
    if remaining == 0 {
        let _ = git(workspace, &["add", "--", &safe_rel]).await?;
    }
    Ok(remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff3_ancestor_section_never_leaks_into_ours_or_theirs() {
        let diff3 = "\
before
<<<<<<< HEAD
ours_line_1
ours_line_2
||||||| merged common ancestors
ancestor_secret_1
ancestor_secret_2
=======
theirs_line_1
>>>>>>> branch
after
";
        let hunks = parse_conflict_hunks(diff3);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].ours, "ours_line_1\nours_line_2");
        assert_eq!(hunks[0].theirs, "theirs_line_1");

        assert_eq!(
            resolve_conflict_in_text(diff3, true),
            "before\nours_line_1\nours_line_2\nafter\n"
        );
        assert_eq!(
            resolve_conflict_in_text(diff3, false),
            "before\ntheirs_line_1\nafter\n"
        );
        assert_eq!(
            resolve_single_conflict_hunk(diff3, 0, ConflictResolutionChoice::Ours),
            "before\nours_line_1\nours_line_2\nafter\n"
        );
        assert_eq!(
            resolve_single_conflict_hunk(diff3, 0, ConflictResolutionChoice::Theirs),
            "before\ntheirs_line_1\nafter\n"
        );
        assert_eq!(
            resolve_single_conflict_hunk(diff3, 0, ConflictResolutionChoice::Both),
            "before\nours_line_1\nours_line_2\ntheirs_line_1\nafter\n"
        );
    }
}
