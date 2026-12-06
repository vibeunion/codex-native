use super::file_guard::{format_post_edit_diagnostics, FileReadTracker};
use super::{Tool, WorkspacePath};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
enum PatchHunkLine {
    Context(String),
    Remove(String),
    Add(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PatchHunk {
    header: Option<String>,
    lines: Vec<PatchHunkLine>,
}

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum PatchOperation {
    AddFile {
        path: String,
        content: String,
    },
    DeleteFile {
        path: String,
    },
    UpdateFile {
        path: String,
        move_to: Option<String>,
        hunks: Vec<PatchHunk>,
    },
}

enum StagedWrite {
    Write {
        dest: PathBuf,
        display_path: String,
        content: String,
        created: bool,
    },
    MoveWrite {
        src: PathBuf,
        dest: PathBuf,
        from_display: String,
        to_display: String,
        content: String,
    },
    Delete {
        target: PathBuf,
        display_path: String,
    },
}

/// Extracts all workspace-relative file paths referenced by a Codex structured patch.
pub fn extract_patch_paths(patch_text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for raw_line in patch_text.lines() {
        let line = raw_line.trim_end_matches('\r');
        let path = line
            .strip_prefix("*** Update File: ")
            .or_else(|| line.strip_prefix("*** Add File: "))
            .or_else(|| line.strip_prefix("*** Delete File: "))
            .or_else(|| line.strip_prefix("*** Move to: "))
            .map(str::trim)
            .filter(|p| !p.is_empty());
        if let Some(p) = path {
            if !paths.iter().any(|existing| existing == p) {
                paths.push(p.to_string());
            }
        }
    }
    paths
}

fn parse_patch(raw: &str) -> Result<Vec<PatchOperation>> {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let Some(begin_idx) = lines.iter().position(|l| l.trim() == "*** Begin Patch") else {
        bail!("Patch must start with '*** Begin Patch'");
    };
    let Some(end_rel) = lines[begin_idx + 1..]
        .iter()
        .position(|l| l.trim() == "*** End Patch")
    else {
        bail!("Patch must end with '*** End Patch'");
    };
    let body = &lines[begin_idx + 1..begin_idx + 1 + end_rel];
    let mut ops = Vec::new();
    let mut i = 0usize;

    while i < body.len() {
        let line = body[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            let path = path.trim().to_string();
            if path.is_empty() {
                bail!("'*** Add File:' requires a non-empty path");
            }
            i += 1;
            let mut content_lines = Vec::new();
            while i < body.len() && !body[i].starts_with("*** ") {
                let Some(added) = body[i].strip_prefix('+') else {
                    bail!("Add File line in '{path}' must start with '+': {}", body[i]);
                };
                content_lines.push(added.to_string());
                i += 1;
            }
            let mut content = content_lines.join("\n");
            if !content_lines.is_empty() {
                content.push('\n');
            }
            ops.push(PatchOperation::AddFile { path, content });
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            let path = path.trim().to_string();
            if path.is_empty() {
                bail!("'*** Delete File:' requires a non-empty path");
            }
            i += 1;
            ops.push(PatchOperation::DeleteFile { path });
        } else if let Some(path) = line.strip_prefix("*** Update File: ") {
            let path = path.trim().to_string();
            if path.is_empty() {
                bail!("'*** Update File:' requires a non-empty path");
            }
            i += 1;
            let mut move_to = None;
            if i < body.len() {
                if let Some(dest) = body[i].strip_prefix("*** Move to: ") {
                    let dest = dest.trim().to_string();
                    if dest.is_empty() {
                        bail!("'*** Move to:' requires a non-empty path");
                    }
                    move_to = Some(dest);
                    i += 1;
                }
            }
            let mut hunks = Vec::new();
            let mut current_header: Option<Option<String>> = None;
            let mut current_lines: Vec<PatchHunkLine> = Vec::new();

            while i < body.len() && !body[i].starts_with("*** ") {
                let hunk_line = body[i];
                if hunk_line.starts_with("@@") {
                    if let Some(hdr) = current_header.take() {
                        hunks.push(PatchHunk {
                            header: hdr,
                            lines: std::mem::take(&mut current_lines),
                        });
                    }
                    let hint = hunk_line.trim_start_matches('@').trim().to_string();
                    current_header = Some((!hint.is_empty()).then_some(hint));
                    i += 1;
                    continue;
                }
                if hunk_line == "\\ No newline at end of file" {
                    i += 1;
                    continue;
                }
                if current_header.is_none() {
                    current_header = Some(None);
                }
                if let Some(rest) = hunk_line.strip_prefix('+') {
                    current_lines.push(PatchHunkLine::Add(rest.to_string()));
                } else if let Some(rest) = hunk_line.strip_prefix('-') {
                    current_lines.push(PatchHunkLine::Remove(rest.to_string()));
                } else if let Some(rest) = hunk_line.strip_prefix(' ') {
                    current_lines.push(PatchHunkLine::Context(rest.to_string()));
                } else {
                    current_lines.push(PatchHunkLine::Context(hunk_line.to_string()));
                }
                i += 1;
            }
            if let Some(hdr) = current_header.take() {
                hunks.push(PatchHunk {
                    header: hdr,
                    lines: current_lines,
                });
            }
            if hunks.is_empty() && move_to.is_none() {
                bail!("Update File block for '{path}' has no hunks or Move target");
            }
            ops.push(PatchOperation::UpdateFile {
                path,
                move_to,
                hunks,
            });
        } else {
            bail!("Unexpected directive inside patch: {line}");
        }
    }

    if ops.is_empty() {
        bail!("Patch contained no file operations");
    }
    Ok(ops)
}

fn apply_hunks_to_text(path: &str, original: &str, hunks: &[PatchHunk]) -> Result<String> {
    let had_trailing_newline = original.ends_with('\n');
    let normalized = original.replace("\r\n", "\n");
    let mut file_lines: Vec<String> = normalized.lines().map(str::to_string).collect();
    let mut cursor = 0usize;

    for (hunk_idx, hunk) in hunks.iter().enumerate() {
        let expected: Vec<&str> = hunk
            .lines
            .iter()
            .filter_map(|l| match l {
                PatchHunkLine::Context(s) | PatchHunkLine::Remove(s) => Some(s.as_str()),
                PatchHunkLine::Add(_) => None,
            })
            .collect();
        let replacement: Vec<String> = hunk
            .lines
            .iter()
            .filter_map(|l| match l {
                PatchHunkLine::Context(s) | PatchHunkLine::Add(s) => Some(s.clone()),
                PatchHunkLine::Remove(_) => None,
            })
            .collect();

        let match_pos = if expected.is_empty() {
            if let Some(hint) = &hunk.header {
                file_lines
                    .iter()
                    .enumerate()
                    .skip(cursor)
                    .find(|(_, line)| line.contains(hint.as_str()))
                    .map(|(idx, _)| idx + 1)
                    .unwrap_or(file_lines.len())
            } else {
                file_lines.len()
            }
        } else {
            if expected.len() > file_lines.len() {
                bail!(
                    "Hunk #{} failed to match expected context in '{}'",
                    hunk_idx + 1,
                    path
                );
            }
            let mut exact_matches = Vec::new();
            let max_start = file_lines.len() - expected.len();
            if cursor <= max_start {
                for pos in cursor..=max_start {
                    if file_lines[pos..pos + expected.len()]
                        .iter()
                        .map(String::as_str)
                        .eq(expected.iter().copied())
                    {
                        exact_matches.push(pos);
                    }
                }
            }
            if exact_matches.is_empty() {
                // Retry ignoring leading/trailing whitespace on context lines as a fallback.
                let mut trimmed_matches = Vec::new();
                for pos in 0..=max_start {
                    if file_lines[pos..pos + expected.len()]
                        .iter()
                        .zip(expected.iter())
                        .all(|(a, b)| a.trim() == b.trim())
                    {
                        trimmed_matches.push(pos);
                    }
                }
                if trimmed_matches.len() == 1 {
                    trimmed_matches[0]
                } else {
                    bail!(
                        "Hunk #{} failed to match expected context in '{}'",
                        hunk_idx + 1,
                        path
                    );
                }
            } else {
                exact_matches[0]
            }
        };

        let remove_len = expected.len();
        file_lines.splice(match_pos..match_pos + remove_len, replacement.clone());
        cursor = match_pos + replacement.len();
    }

    let mut out = file_lines.join("\n");
    if (had_trailing_newline || original.is_empty()) && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

pub struct ApplyPatchTool {
    workspace: WorkspacePath,
    read_tracker: Option<Arc<FileReadTracker>>,
    lsp: Option<Arc<crate::lsp::LspManager>>,
}

impl ApplyPatchTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace: WorkspacePath::new(workspace_dir),
            read_tracker: None,
            lsp: None,
        }
    }

    pub fn with_read_tracker(mut self, tracker: Arc<FileReadTracker>) -> Self {
        self.read_tracker = Some(tracker);
        self
    }

    pub fn with_lsp(mut self, lsp: Arc<crate::lsp::LspManager>) -> Self {
        self.lsp = Some(lsp);
        self
    }
}

#[async_trait]
impl Tool for ApplyPatchTool {
    fn name(&self) -> &str {
        "apply_patch"
    }

    fn description(&self) -> &str {
        "Apply a structured multi-file patch (*** Begin Patch ... *** End Patch) atomically inside the workspace."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "patch": {
                    "type": "string",
                    "description": "Structured patch starting with '*** Begin Patch' and ending with '*** End Patch'"
                }
            },
            "required": ["patch"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let patch_text = arguments
            .get("patch")
            .or_else(|| arguments.get("input"))
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing required 'patch' argument"))?;

        let ops = parse_patch(patch_text)?;
        let mut staged = Vec::with_capacity(ops.len());

        // Phase 1: Validate all workspace paths and compute all patched file contents in memory first.
        for op in ops {
            match op {
                PatchOperation::AddFile { path, content } => {
                    let dest = self.workspace.for_write(&path)?;
                    if dest.exists() {
                        bail!("Add File target already exists: {path}");
                    }
                    staged.push(StagedWrite::Write {
                        dest,
                        display_path: path,
                        content,
                        created: true,
                    });
                }
                PatchOperation::DeleteFile { path } => {
                    let target = self.workspace.existing(&path)?;
                    if let Some(tracker) = &self.read_tracker {
                        tracker.check_before_modify(&target, true)?;
                    }
                    staged.push(StagedWrite::Delete {
                        target,
                        display_path: path,
                    });
                }
                PatchOperation::UpdateFile {
                    path,
                    move_to,
                    hunks,
                } => {
                    let src = self.workspace.existing(&path)?;
                    if let Some(tracker) = &self.read_tracker {
                        tracker.check_before_modify(&src, true)?;
                    }
                    let original = tokio::fs::read_to_string(&src)
                        .await
                        .with_context(|| format!("Failed to read {path}"))?;
                    let updated = apply_hunks_to_text(&path, &original, &hunks)?;
                    if let Some(new_path) = move_to {
                        let dest = self.workspace.for_write(&new_path)?;
                        staged.push(StagedWrite::MoveWrite {
                            src,
                            dest,
                            from_display: path,
                            to_display: new_path,
                            content: updated,
                        });
                    } else {
                        staged.push(StagedWrite::Write {
                            dest: src,
                            display_path: path,
                            content: updated,
                            created: false,
                        });
                    }
                }
            }
        }

        // Phase 2: All operations succeeded validation; commit changes to disk.
        let mut summary = Vec::with_capacity(staged.len());
        let mut modified_paths = Vec::new();
        for item in staged {
            match item {
                StagedWrite::Write {
                    dest,
                    display_path,
                    content,
                    created,
                } => {
                    if let Some(parent) = dest.parent() {
                        tokio::fs::create_dir_all(parent).await?;
                    }
                    tokio::fs::write(&dest, &content).await?;
                    if let Some(tracker) = &self.read_tracker {
                        tracker.record_write(&dest, &content);
                    }
                    modified_paths.push(dest);
                    summary.push(format!(
                        "{} {}",
                        if created { "A" } else { "M" },
                        display_path
                    ));
                }
                StagedWrite::MoveWrite {
                    src,
                    dest,
                    from_display,
                    to_display,
                    content,
                } => {
                    if let Some(parent) = dest.parent() {
                        tokio::fs::create_dir_all(parent).await?;
                    }
                    tokio::fs::write(&dest, &content).await?;
                    if let Some(tracker) = &self.read_tracker {
                        tracker.record_write(&dest, &content);
                    }
                    modified_paths.push(dest.clone());
                    if src != dest && src.exists() {
                        tokio::fs::remove_file(&src).await?;
                    }
                    summary.push(format!("R {from_display} -> {to_display}"));
                }
                StagedWrite::Delete {
                    target,
                    display_path,
                } => {
                    tokio::fs::remove_file(&target).await?;
                    summary.push(format!("D {display_path}"));
                }
            }
        }

        let diag_suffix = format_post_edit_diagnostics(&self.lsp, &modified_paths).await;
        Ok(format!(
            "Applied patch cleanly to {} file(s):\n{}{diag_suffix}",
            summary.len(),
            summary.join("\n")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn applies_add_update_move_delete_and_rolls_back_atomically_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("lib.rs"), "fn alpha() {\n    1\n}\n").unwrap();
        std::fs::write(dir.path().join("obsolete.txt"), "old\n").unwrap();

        let tool = ApplyPatchTool::new(dir.path().to_path_buf());

        let ok_patch = "\
*** Begin Patch
*** Update File: lib.rs
@@ fn alpha() {
 fn alpha() {
-    1
+    2
 }
*** Add File: sub/new_mod.rs
+pub fn added() -> bool {
+    true
+}
*** Delete File: obsolete.txt
*** End Patch";

        let out = tool.execute(json!({ "patch": ok_patch })).await.unwrap();
        assert!(out.contains("M lib.rs"));
        assert!(out.contains("A sub/new_mod.rs"));
        assert!(out.contains("D obsolete.txt"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("lib.rs")).unwrap(),
            "fn alpha() {\n    2\n}\n"
        );
        assert!(!dir.path().join("obsolete.txt").exists());
        assert!(dir.path().join("sub/new_mod.rs").is_file());

        // Atomic failure test: first file Add must NOT happen if second Update fails.
        let bad_patch = "\
*** Begin Patch
*** Add File: should_not_exist.txt
+hello
*** Update File: lib.rs
@@
-non_existent_line
+replacement
*** End Patch";
        assert!(tool.execute(json!({ "patch": bad_patch })).await.is_err());
        assert!(!dir.path().join("should_not_exist.txt").exists());
    }

    #[test]
    fn extract_patch_paths_finds_all_directives() {
        let patch = "\
*** Begin Patch
*** Add File: a.rs
+x
*** Update File: b.rs
*** Move to: c.rs
@@
-1
+2
*** Delete File: d.rs
*** End Patch";
        assert_eq!(
            extract_patch_paths(patch),
            vec!["a.rs", "b.rs", "c.rs", "d.rs"]
        );
    }

    #[tokio::test]
    async fn hunk_longer_than_file_returns_error_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("short.txt"), "only_one_line\n").unwrap();
        let tool = ApplyPatchTool::new(dir.path().to_owned());
        let long_patch = "\
*** Begin Patch
*** Update File: short.txt
@@
 only_one_line
 extra_line_2
 extra_line_3
-old
+new
*** End Patch";
        assert!(tool.execute(json!({ "patch": long_patch })).await.is_err());
    }
}
