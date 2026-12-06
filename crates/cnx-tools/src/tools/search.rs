use anyhow::{Context, Result};
use async_trait::async_trait;
use regex::Regex;
use serde_json::Value;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::fs;

use super::{Tool, WorkspacePath};

const WALK_BATCH_SIZE: usize = 32;

fn normalized_relative_path(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn search_result_limit(arguments: &Value) -> Result<usize> {
    let Some(input) = arguments.get("max_results") else {
        return Ok(100);
    };
    let limit = input
        .as_u64()
        .filter(|limit| (1..=10_000).contains(limit))
        .ok_or_else(|| anyhow::anyhow!("max_results must be an integer between 1 and 10000"))?;
    Ok(limit as usize)
}

/// Depth-first traversal whose filesystem operations and directory boundaries
/// yield to the runtime. Dropping a search drops this traversal as well.
struct SearchWalk {
    root: Option<PathBuf>,
    pending_dir: Option<PathBuf>,
    directories: Vec<std::fs::ReadDir>,
    buffered: VecDeque<(PathBuf, bool)>,
    pending_err: Option<anyhow::Error>,
    workspace_root: Option<PathBuf>,
    ignore: Arc<crate::workspace_context::IgnoreRules>,
}
impl SearchWalk {
    fn new(root: PathBuf) -> Self {
        Self {
            root: Some(root),
            pending_dir: None,
            directories: Vec::new(),
            buffered: VecDeque::new(),
            pending_err: None,
            workspace_root: None,
            ignore: Arc::new(crate::workspace_context::IgnoreRules::default()),
        }
    }

    fn with_ignore(
        root: PathBuf,
        workspace_root: PathBuf,
        ignore: crate::workspace_context::IgnoreRules,
    ) -> Self {
        Self {
            root: Some(root),
            pending_dir: None,
            directories: Vec::new(),
            buffered: VecDeque::new(),
            pending_err: None,
            workspace_root: Some(workspace_root),
            ignore: Arc::new(ignore),
        }
    }

    async fn next(&mut self) -> Result<Option<(PathBuf, bool)>> {
        if let Some(item) = self.buffered.pop_front() {
            return Ok(Some(item));
        }
        if let Some(err) = self.pending_err.take() {
            return Err(err);
        }
        if let Some(root) = self.root.take() {
            let metadata = fs::metadata(&root)
                .await
                .with_context(|| format!("Failed to inspect search path: {}", root.display()))?;
            if metadata.is_dir() {
                self.pending_dir = Some(root.clone());
            }
            return Ok(Some((root, metadata.is_file())));
        }
        if self.pending_dir.is_none() && self.directories.is_empty() {
            return Ok(None);
        }

        tokio::task::yield_now().await;

        let mut pending_dir = self.pending_dir.take();
        let mut directories = std::mem::take(&mut self.directories);
        let ws_root = self.workspace_root.clone();
        let ignore = Arc::clone(&self.ignore);

        let (next_pending, next_dirs, mut batch, err) = tokio::task::spawn_blocking(move || {
            let mut batch = VecDeque::with_capacity(WALK_BATCH_SIZE);
            let mut err: Option<anyhow::Error> = None;
            while batch.len() < WALK_BATCH_SIZE {
                if let Some(path) = pending_dir.take() {
                    match std::fs::read_dir(&path)
                        .with_context(|| format!("Failed to search directory: {}", path.display()))
                    {
                        Ok(rd) => directories.push(rd),
                        Err(e) => {
                            err = Some(e);
                            break;
                        }
                    }
                }
                let Some(directory) = directories.last_mut() else {
                    break;
                };
                let entry = match directory.next() {
                    Some(Ok(entry)) => entry,
                    Some(Err(e)) => {
                        err = Some(
                            anyhow::Error::new(e)
                                .context("Failed to read a search directory entry"),
                        );
                        break;
                    }
                    None => {
                        directories.pop();
                        continue;
                    }
                };
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || name == "target" || name == "node_modules" {
                    continue;
                }
                let path = entry.path();
                let kind = match entry
                    .file_type()
                    .with_context(|| format!("Failed to inspect search entry: {}", path.display()))
                {
                    Ok(k) => k,
                    Err(e) => {
                        err = Some(e);
                        break;
                    }
                };
                if let Some(ws) = &ws_root {
                    let rel = path.strip_prefix(ws).unwrap_or(&path);
                    if ignore.is_ignored(rel, kind.is_dir()) {
                        continue;
                    }
                }
                if kind.is_dir() {
                    pending_dir = Some(path.clone());
                    batch.push_back((path, false));
                    // Yield the directory before descending so caller cancellation or missing-dir
                    // checks observe the exact directory boundary.
                    break;
                }
                batch.push_back((path, kind.is_file()));
            }
            (pending_dir, directories, batch, err)
        })
        .await
        .context("Search traversal worker panicked")?;

        self.pending_dir = next_pending;
        self.directories = next_dirs;
        let first = batch.pop_front();
        self.buffered = batch;
        self.pending_err = err;

        if let Some(item) = first {
            return Ok(Some(item));
        }
        if let Some(err) = self.pending_err.take() {
            return Err(err);
        }
        Ok(None)
    }
}

pub struct GrepTool {
    workspace: WorkspacePath,
}

impl GrepTool {
    pub fn new(workspace_dir: PathBuf) -> Self {
        Self {
            workspace: WorkspacePath::new(workspace_dir),
        }
    }
}

#[async_trait]
impl Tool for GrepTool {
    fn name(&self) -> &str {
        "grep"
    }

    fn description(&self) -> &str {
        "Search file contents for a regex pattern within the workspace. Recursive searches skip non-UTF-8 files; explicit file read errors and traversal errors are reported."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regular expression pattern to search for"
                },
                "path": {
                    "type": "string",
                    "description": "Subdirectory or file path to search in (relative to workspace)",
                    "default": "."
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maximum matching lines to return",
                    "default": 100
                }
            },
            "required": ["pattern"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let pattern_str = arguments["pattern"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'pattern'"))?;
        let sub_path = match arguments.get("path") {
            Some(input) => input
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("path must be a string"))?,
            None => ".",
        };
        let max_results = search_result_limit(&arguments)?;
        let workspace_root = self.workspace.root()?;
        let root = self.workspace.existing(sub_path)?;
        let explicit_file = fs::metadata(&root)
            .await
            .with_context(|| format!("Failed to inspect search path: {}", root.display()))?
            .is_file();

        let re = Regex::new(pattern_str)?;
        let mut matches = Vec::new();

        let mut entries = if explicit_file {
            SearchWalk::new(root)
        } else {
            let ignore = crate::workspace_context::load_ignore_rules(&workspace_root);
            SearchWalk::with_ignore(root, workspace_root.clone(), ignore)
        };
        const MAX_GREP_FILE_BYTES: u64 = 4 * 1024 * 1024;
        const GREP_BATCH_SIZE: usize = 64;

        let process_batch = |batch: Vec<PathBuf>,
                             ws_root: PathBuf,
                             re_inner: Regex,
                             explicit: bool,
                             remaining: usize|
         -> Result<Vec<String>> {
            use std::io::Read;
            let mut batch_matches = Vec::new();
            let mut read_buf = Vec::with_capacity(64 * 1024);
            let mut probe = [0u8; 8192];
            for path in batch {
                if batch_matches.len() >= remaining {
                    break;
                }
                let mut file = match std::fs::File::open(&path) {
                    Ok(f) => f,
                    Err(err) if !explicit => {
                        let _ = err;
                        continue;
                    }
                    Err(err) => {
                        return Err(err).with_context(|| {
                            format!("Failed to read search file: {}", path.display())
                        });
                    }
                };
                const MAX_EXPLICIT_GREP_FILE_BYTES: u64 = 16 * 1024 * 1024;
                if let Ok(meta) = file.metadata() {
                    if !explicit && meta.len() > MAX_GREP_FILE_BYTES {
                        continue;
                    }
                    if explicit && meta.len() > MAX_EXPLICIT_GREP_FILE_BYTES {
                        anyhow::bail!("Search file exceeds 16 MiB limit: {}", path.display());
                    }
                }
                let first_read = match file.read(&mut probe) {
                    Ok(n) => n,
                    Err(err) if !explicit => {
                        let _ = err;
                        continue;
                    }
                    Err(err) => {
                        return Err(err).with_context(|| {
                            format!("Failed to read search file: {}", path.display())
                        });
                    }
                };
                if !explicit && probe[..first_read].contains(&0) {
                    continue;
                }
                read_buf.clear();
                read_buf.extend_from_slice(&probe[..first_read]);
                if first_read == probe.len() {
                    if explicit {
                        let remaining_cap =
                            MAX_EXPLICIT_GREP_FILE_BYTES.saturating_sub(first_read as u64);
                        if let Err(err) = (&mut file)
                            .take(remaining_cap.saturating_add(1))
                            .read_to_end(&mut read_buf)
                        {
                            return Err(err).with_context(|| {
                                format!("Failed to read search file: {}", path.display())
                            });
                        }
                        if read_buf.len() as u64 > MAX_EXPLICIT_GREP_FILE_BYTES {
                            anyhow::bail!("Search file exceeds 16 MiB limit: {}", path.display());
                        }
                    } else {
                        let remaining_cap = MAX_GREP_FILE_BYTES.saturating_sub(first_read as u64);
                        if (&mut file)
                            .take(remaining_cap.saturating_add(1))
                            .read_to_end(&mut read_buf)
                            .is_err()
                            || read_buf.len() as u64 > MAX_GREP_FILE_BYTES
                        {
                            continue;
                        }
                    }
                }
                let content = match std::str::from_utf8(&read_buf) {
                    Ok(s) => s,
                    Err(err) => {
                        if !explicit {
                            continue;
                        }
                        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, err))
                            .with_context(|| {
                                format!("Failed to read search file: {}", path.display())
                            });
                    }
                };
                if !re_inner.is_match(content) {
                    if read_buf.capacity() > 512 * 1024 {
                        read_buf.clear();
                        read_buf.shrink_to(64 * 1024);
                    }
                    continue;
                }
                let rel_str =
                    normalized_relative_path(path.strip_prefix(&ws_root).unwrap_or(&path));
                for (idx, line) in content.lines().enumerate() {
                    if re_inner.is_match(line) {
                        batch_matches.push(format!("{}:{}: {}", rel_str, idx + 1, line.trim()));
                        if batch_matches.len() >= remaining {
                            break;
                        }
                    }
                }
                if read_buf.capacity() > 512 * 1024 {
                    read_buf.clear();
                    read_buf.shrink_to(64 * 1024);
                }
            }
            Ok(batch_matches)
        };

        let mut batch = Vec::with_capacity(GREP_BATCH_SIZE);
        loop {
            while batch.len() < GREP_BATCH_SIZE {
                let Some((path, is_file)) = entries.next().await? else {
                    break;
                };
                if is_file {
                    batch.push(path);
                }
            }
            if batch.is_empty() {
                break;
            }
            let current_batch = std::mem::take(&mut batch);
            let remaining = max_results.saturating_sub(matches.len());
            if remaining == 0 {
                break;
            }
            let ws_root = workspace_root.clone();
            let re_inner = re.clone();
            let batch_hits = tokio::task::spawn_blocking(move || {
                process_batch(current_batch, ws_root, re_inner, explicit_file, remaining)
            })
            .await
            .context("Grep worker task panicked")??;
            matches.extend(batch_hits);
            if matches.len() >= max_results {
                break;
            }
        }

        if matches.is_empty() {
            Ok(format!("No matches found for regex: {:?}", pattern_str))
        } else {
            Ok(matches.join("\n"))
        }
    }
}

pub struct FindTool {
    workspace: WorkspacePath,
}

impl FindTool {
    pub fn new(workspace_dir: PathBuf) -> Self {
        Self {
            workspace: WorkspacePath::new(workspace_dir),
        }
    }
}

#[async_trait]
impl Tool for FindTool {
    fn name(&self) -> &str {
        "find"
    }

    fn description(&self) -> &str {
        "Find file and directory paths matching a substring or pattern in the workspace."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Substring to search for in file paths"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maximum number of results to return",
                    "default": 100
                }
            },
            "required": ["pattern"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let pattern_str = arguments["pattern"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'pattern'"))?
            .to_lowercase();
        let max_results = search_result_limit(&arguments)?;

        let mut matches = Vec::new();
        let workspace_root = self.workspace.root()?;
        let ignore = crate::workspace_context::load_ignore_rules(&workspace_root);
        let mut entries =
            SearchWalk::with_ignore(workspace_root.clone(), workspace_root.clone(), ignore);
        while let Some((path, _)) = entries.next().await? {
            let rel = path.strip_prefix(&workspace_root).unwrap_or(&path);
            let rel_str = normalized_relative_path(rel);
            if contains_ignore_case(&rel_str, &pattern_str) {
                matches.push(rel_str);
                if matches.len() >= max_results {
                    break;
                }
            }
        }

        if matches.is_empty() {
            Ok(format!("No files found matching {:?}", pattern_str))
        } else {
            Ok(matches.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn traversal_yields_and_can_be_cancelled_after_starting() {
        let root = tempfile::tempdir().unwrap();
        for index in 0..512 {
            std::fs::write(root.path().join(format!("file-{index}")), "evidence").unwrap();
        }
        let mut entries = SearchWalk::new(root.path().to_owned());
        let (started, waiting) = tokio::sync::oneshot::channel();
        let scan = tokio::spawn(async move {
            let mut started = Some(started);
            let mut count = 0;
            while entries.next().await.unwrap().is_some() {
                count += 1;
                if count == 64 {
                    let _ = started.take().unwrap().send(());
                }
            }
            count
        });
        waiting.await.unwrap();
        // On a single-thread runtime this requires the traversal to yield while
        // there is still work, not merely before or after the complete scan.
        assert!(!scan.is_finished());
        scan.abort();
        assert!(scan.await.unwrap_err().is_cancelled());
    }

    #[tokio::test]
    async fn traversal_preserves_exclusions_and_nested_matches() {
        let root = tempfile::tempdir().unwrap();
        for directory in ["src", ".hidden", "target", "node_modules"] {
            std::fs::create_dir(root.path().join(directory)).unwrap();
            std::fs::write(root.path().join(directory).join("hit.txt"), "needle").unwrap();
        }
        let find = FindTool::new(root.path().to_owned())
            .execute(serde_json::json!({"pattern":"hit"}))
            .await
            .unwrap();
        assert_eq!(find, "src/hit.txt");
        let grep = GrepTool::new(root.path().to_owned())
            .execute(serde_json::json!({"pattern":"needle"}))
            .await
            .unwrap();
        assert_eq!(grep, "src/hit.txt:1: needle");
    }

    #[tokio::test]
    async fn traversal_reports_missing_root_instead_of_an_empty_walk() {
        let root = tempfile::tempdir().unwrap();
        let mut entries = SearchWalk::new(root.path().join("missing"));
        let error = entries.next().await.unwrap_err();
        assert!(format!("{error:#}").contains("missing"));
    }

    #[tokio::test]
    async fn traversal_reports_directory_disappearing_before_descent() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("removed");
        std::fs::create_dir(&directory).unwrap();
        let mut entries = SearchWalk::new(directory.clone());
        assert_eq!(
            entries.next().await.unwrap(),
            Some((directory.clone(), false))
        );
        std::fs::remove_dir(&directory).unwrap();
        let error = entries.next().await.unwrap_err();
        assert!(format!("{error:#}").contains("removed"));
    }

    #[tokio::test]
    async fn search_tools_respect_zcodeignore() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("src")).unwrap();
        std::fs::create_dir(root.path().join("ignored_dir")).unwrap();
        std::fs::write(root.path().join(".zcodeignore"), "ignored_dir/\n*.secret\n").unwrap();
        std::fs::write(root.path().join("src/app.rs"), "needle").unwrap();
        std::fs::write(root.path().join("src/key.secret"), "needle").unwrap();
        std::fs::write(root.path().join("ignored_dir/hit.txt"), "needle").unwrap();

        let find = FindTool::new(root.path().to_owned())
            .execute(serde_json::json!({"pattern": "."}))
            .await
            .unwrap();
        assert!(find.contains("src/app.rs"));
        assert!(!find.contains("key.secret"));
        assert!(!find.contains("ignored_dir"));

        let grep = GrepTool::new(root.path().to_owned())
            .execute(serde_json::json!({"pattern": "needle"}))
            .await
            .unwrap();
        assert_eq!(grep, "src/app.rs:1: needle");
    }

    #[tokio::test]
    async fn grep_directory_search_skips_oversized_files() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("small.txt"), "needle here").unwrap();
        let big = "xneedle\n".repeat(600_000); // > 4 MiB
        std::fs::write(root.path().join("huge.log"), big).unwrap();

        let grep = GrepTool::new(root.path().to_owned())
            .execute(serde_json::json!({"pattern": "needle"}))
            .await
            .unwrap();
        assert_eq!(grep, "small.txt:1: needle here");
    }

    #[tokio::test]
    async fn grep_skips_binary_nul_files_and_find_is_case_insensitive() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("BinaryBlob.bin"), b"abc\0needle\0xyz").unwrap();
        std::fs::write(root.path().join("MyNotes.md"), "first\nNEEDLE line\n").unwrap();

        let grep = GrepTool::new(root.path().to_owned())
            .execute(serde_json::json!({"pattern": "(?i)needle"}))
            .await
            .unwrap();
        assert_eq!(grep, "MyNotes.md:2: NEEDLE line");

        let find = FindTool::new(root.path().to_owned())
            .execute(serde_json::json!({"pattern": "mynotes"}))
            .await
            .unwrap();
        assert_eq!(find, "MyNotes.md");
    }

    #[tokio::test]
    async fn grep_explicit_file_rejects_oversized_file() {
        let root = tempfile::tempdir().unwrap();
        let big_path = root.path().join("giant.log");
        let file = std::fs::File::create(&big_path).unwrap();
        file.set_len(17 * 1024 * 1024).unwrap();

        let err = GrepTool::new(root.path().to_owned())
            .execute(serde_json::json!({"pattern": "needle", "path": "giant.log"}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("16 MiB"));
    }
}
