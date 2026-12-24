use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

use super::file_guard::{format_post_edit_diagnostics, FileReadTracker};
use super::{Tool, ToolExecutionOutput, WorkspacePath};

pub struct ReadFileTool {
    workspace: WorkspacePath,
    read_tracker: Option<Arc<FileReadTracker>>,
}

impl ReadFileTool {
    pub fn new(workspace_dir: PathBuf) -> Self {
        Self {
            workspace: WorkspacePath::new(workspace_dir),
            read_tracker: None,
        }
    }

    pub fn with_read_tracker(mut self, tracker: Arc<FileReadTracker>) -> Self {
        self.read_tracker = Some(tracker);
        self
    }
}

#[async_trait]
impl Tool for ReadFileTool {
    fn name(&self) -> &str {
        "read_file"
    }

    fn description(&self) -> &str {
        "Read contents of a file with optional line range (start_line, end_line, 1-indexed). Image files are returned as multimodal image input for vision-capable models."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to read"
                },
                "start_line": {
                    "type": "integer",
                    "description": "Optional start line number (1-indexed, inclusive)"
                },
                "end_line": {
                    "type": "integer",
                    "description": "Optional end line number (1-indexed, inclusive)"
                }
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        Ok(self.execute_rich(arguments).await?.text)
    }

    async fn execute_rich(&self, arguments: Value) -> Result<ToolExecutionOutput> {
        const MAX_FS_READ_BYTES: usize = 16 * 1024 * 1024;
        const MAX_FS_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
        let path_str = arguments["path"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'path'"))?;
        let full_path = self.workspace.existing(path_str)?;

        if is_image_file(&full_path) {
            let meta = tokio::fs::metadata(&full_path).await?;
            if meta.len() > MAX_FS_IMAGE_BYTES {
                bail!(
                    "Image file '{}' exceeds 20 MiB tool read limit",
                    full_path.display()
                );
            }
            let raw = tokio::fs::read(&full_path).await?;
            let format = image_format_for_path(&full_path);
            let processed = crate::tools::image_utils::process_encoded_image(
                &raw,
                format,
                crate::tools::image_utils::DEFAULT_MAX_IMAGE_EDGE,
                82,
            )
            .with_context(|| format!("Failed to decode image: {:?}", full_path))?;
            use base64::Engine as _;
            let attachment = cnx_protocol::types::ImageAttachment {
                mime_type: processed.mime_type.clone(),
                data_base64: base64::engine::general_purpose::STANDARD.encode(&processed.bytes),
                width: Some(processed.width),
                height: Some(processed.height),
            };
            let text = format!(
                "Image file '{}' ({}x{}, {}): attached as image input.",
                path_str, processed.original_width, processed.original_height, processed.mime_type
            );
            return Ok(ToolExecutionOutput::with_images(text, vec![attachment]));
        }

        if crate::tools::office::is_supported_office_document_path(&full_path) {
            const MAX_OFFICE_DOCUMENT_CHARS: usize = 48_000;
            let extracted_path = full_path.clone();
            let text = tokio::task::spawn_blocking(move || {
                crate::tools::office::extract_office_document_text(
                    &extracted_path,
                    MAX_OFFICE_DOCUMENT_CHARS,
                )
            })
            .await
            .context("Office document extraction worker panicked")?
            .with_context(|| format!("Failed to extract document text: {:?}", full_path))?;
            return Ok(ToolExecutionOutput::text(format!(
                "Document text extracted from '{}':\n\n{}",
                path_str, text
            )));
        }

        let content = read_utf8_file_bounded(&full_path, MAX_FS_READ_BYTES)
            .await
            .with_context(|| format!("Failed to read file: {:?}", full_path))?;
        if let Some(tracker) = &self.read_tracker {
            tracker.record_read(&full_path, &content);
        }

        let start = line_parameter(&arguments, "start_line")?.unwrap_or(1);
        let requested_end = line_parameter(&arguments, "end_line")?;
        if requested_end.is_some_and(|end| end < start) {
            bail!("end_line must be greater than or equal to start_line");
        }

        use std::fmt::Write;
        let est_lines = requested_end.map_or(64, |end| end.saturating_sub(start) + 1);
        let mut out = String::with_capacity(est_lines.min(512).saturating_mul(64));
        let mut total_lines = 0usize;
        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            total_lines = line_no;
            if line_no < start {
                continue;
            }
            let _ = writeln!(&mut out, "{line_no:4} | {line}");
            if requested_end.is_some_and(|end| line_no >= end) {
                break;
            }
        }
        if start > total_lines {
            return Ok(ToolExecutionOutput::text(format!(
                "File has only {} lines (requested start at line {})",
                total_lines, start
            )));
        }
        Ok(ToolExecutionOutput::text(out))
    }
}

fn is_image_file(path: &std::path::Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tiff" | "tif"
    )
}

fn image_format_for_path(path: &std::path::Path) -> &str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("jpg" | "jpeg") => "jpeg",
        Some("png") => "png",
        _ => "jpeg",
    }
}

async fn read_utf8_file_bounded(path: &std::path::Path, max_bytes: usize) -> Result<String> {
    use tokio::io::AsyncReadExt as _;
    let mut file = tokio::fs::File::open(path).await?;
    let mut buf = Vec::with_capacity(64 * 1024);
    let mut limited = (&mut file).take(max_bytes as u64 + 1);
    limited.read_to_end(&mut buf).await?;
    if buf.len() > max_bytes {
        bail!("File '{}' exceeds 16 MiB tool read limit", path.display());
    }
    String::from_utf8(buf).map_err(|e| anyhow::anyhow!("File is not valid UTF-8: {e}"))
}

fn line_parameter(arguments: &Value, name: &str) -> Result<Option<usize>> {
    arguments
        .get(name)
        .map(|input| {
            let number = input
                .as_u64()
                .filter(|number| *number > 0)
                .with_context(|| format!("{name} must be a positive integer"))?;
            usize::try_from(number).with_context(|| format!("{name} is too large"))
        })
        .transpose()
}

pub struct WriteFileTool {
    workspace: WorkspacePath,
    read_tracker: Option<Arc<FileReadTracker>>,
    lsp: Option<Arc<crate::lsp::LspManager>>,
}

impl WriteFileTool {
    pub fn new(workspace_dir: PathBuf) -> Self {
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
impl Tool for WriteFileTool {
    fn name(&self) -> &str {
        "write_file"
    }

    fn description(&self) -> &str {
        "Write full content to a file (creates directories if they do not exist)."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to create or overwrite"
                },
                "content": {
                    "type": "string",
                    "description": "Content to write into the file"
                },
                "force": {
                    "type": "boolean",
                    "description": "Optional flag to bypass read-before-write check when intentionally overwriting an unread file."
                }
            },
            "required": ["path", "content"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let path_str = arguments["path"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'path'"))?;
        let content = arguments["content"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'content'"))?;

        let force = arguments
            .get("force")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let full_path = self.workspace.for_write(path_str)?;
        if let Some(tracker) = &self.read_tracker {
            tracker.check_before_modify(&full_path, !force)?;
        }
        if let Some(parent) = full_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|err| annotate_fs_write_error(err, parent))?;
        }

        tokio::fs::write(&full_path, content)
            .await
            .map_err(|err| annotate_fs_write_error(err, &full_path))?;
        if let Some(tracker) = &self.read_tracker {
            tracker.record_write(&full_path, content);
        }
        let diag_suffix =
            format_post_edit_diagnostics(&self.lsp, std::slice::from_ref(&full_path)).await;
        Ok(format!(
            "Successfully wrote {} bytes to {:?}{diag_suffix}",
            content.len(),
            full_path
        ))
    }
}

pub struct EditFileTool {
    workspace: WorkspacePath,
    read_tracker: Option<Arc<FileReadTracker>>,
    lsp: Option<Arc<crate::lsp::LspManager>>,
}

impl EditFileTool {
    pub fn new(workspace_dir: PathBuf) -> Self {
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
impl Tool for EditFileTool {
    fn name(&self) -> &str {
        "edit_file"
    }

    fn description(&self) -> &str {
        "Edit a file by precisely replacing an existing target string with new content."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to edit"
                },
                "target_content": {
                    "type": "string",
                    "description": "The exact string within the file to replace"
                },
                "replacement_content": {
                    "type": "string",
                    "description": "The replacement string"
                }
            },
            "required": ["path", "target_content", "replacement_content"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let path_str = arguments["path"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'path'"))?;
        let target = arguments["target_content"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'target_content'"))?;
        let replacement = arguments["replacement_content"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing 'replacement_content'"))?;

        let full_path = self.workspace.existing(path_str)?;
        if let Some(tracker) = &self.read_tracker {
            tracker.check_before_modify(&full_path, true)?;
        }
        let content = read_utf8_file_bounded(&full_path, 16 * 1024 * 1024).await?;

        let mut matches = content.match_indices(target);
        let Some((first_pos, _)) = matches.next() else {
            bail!("target_content not found in {:?}", full_path);
        };
        if matches.next().is_some() {
            let count = 2 + matches.count();
            bail!(
                "target_content found {} times in {:?}; must be unique",
                count,
                full_path
            );
        }

        let mut new_content =
            String::with_capacity(content.len().saturating_sub(target.len()) + replacement.len());
        new_content.push_str(&content[..first_pos]);
        new_content.push_str(replacement);
        new_content.push_str(&content[first_pos + target.len()..]);
        tokio::fs::write(&full_path, &new_content)
            .await
            .map_err(|err| annotate_fs_write_error(err, &full_path))?;
        if let Some(tracker) = &self.read_tracker {
            tracker.record_write(&full_path, &new_content);
        }
        let diag_suffix =
            format_post_edit_diagnostics(&self.lsp, std::slice::from_ref(&full_path)).await;
        Ok(format!(
            "Successfully replaced 1 occurrence in {:?}{diag_suffix}",
            full_path
        ))
    }
}

fn annotate_fs_write_error(err: std::io::Error, target: &std::path::Path) -> anyhow::Error {
    let is_perm =
        err.kind() == std::io::ErrorKind::PermissionDenied || err.raw_os_error() == Some(5);
    if is_perm {
        if cnx_protocol::paths::is_current_process_low_integrity() {
            return anyhow::Error::new(err).context(format!(
                "Write blocked on '{}' because the host process token is running at Windows Low Integrity (MIC S-1-16-4096 No-Write-Up). Modifying target folder NTFS DACLs without fixing the application install directory integrity label `(OI)(CI)M` from an elevated Administrator prompt (or clicking the host banner repair button) will not resolve this",
                target.display()
            ));
        }
        return anyhow::Error::new(err).context(format!(
            "Permission denied writing '{}' (check file read-only attributes, process file locks, or directory ACLs)",
            target.display()
        ));
    }
    anyhow::Error::new(err).context(format!("Failed writing '{}'", target.display()))
}

#[cfg(test)]
mod tests {
    use super::{ReadFileTool, Tool};
    use serde_json::json;

    #[tokio::test]
    async fn rejects_reversed_line_ranges_without_panicking() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sample.txt");
        std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
        let tool = ReadFileTool::new(root.path().to_owned());

        let result = tool
            .execute(json!({
                "path": "sample.txt",
                "start_line": 3,
                "end_line": 2
            }))
            .await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn read_and_edit_tools_stream_ranges_and_replace_single_pass() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("code.rs");
        std::fs::write(&path, "a\nb\nc\nd\n").unwrap();

        let reader = ReadFileTool::new(root.path().to_owned());
        let mid = reader
            .execute(json!({ "path": "code.rs", "start_line": 2, "end_line": 3 }))
            .await
            .unwrap();
        assert_eq!(mid, "   2 | b\n   3 | c\n");
        let past = reader
            .execute(json!({ "path": "code.rs", "start_line": 10 }))
            .await
            .unwrap();
        assert!(past.contains("File has only 4 lines"));

        let editor = super::EditFileTool::new(root.path().to_owned());
        editor
            .execute(json!({
                "path": "code.rs",
                "target_content": "b\nc",
                "replacement_content": "beta\ngamma"
            }))
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "a\nbeta\ngamma\nd\n"
        );

        std::fs::write(&path, "dup\ndup\n").unwrap();
        let err = editor
            .execute(json!({
                "path": "code.rs",
                "target_content": "dup",
                "replacement_content": "uniq"
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("found 2 times"));
    }

    #[tokio::test]
    async fn read_file_extracts_office_document_text() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("deck.pptx");
        let slides = vec![crate::tools::office::PptxSlideInput {
            title: "Quarterly Deck".into(),
            bullets: vec!["Revenue up 42 percent".into()],
            ..Default::default()
        }];
        crate::tools::office::PptxWriter::write_slides_to_file(
            &path,
            &slides,
            &crate::tools::office::PptxWriteOptions::default(),
        )
        .unwrap();
        let reader = ReadFileTool::new(root.path().to_owned());

        let text = reader
            .execute(json!({ "path": "deck.pptx" }))
            .await
            .unwrap();
        assert!(text.contains("Quarterly Deck"), "got: {text}");
        assert!(text.contains("Revenue up 42 percent"), "got: {text}");
    }

    #[tokio::test]
    async fn read_file_returns_image_attachment_for_image_files() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("diagram.png");
        let img = image::RgbImage::from_pixel(8, 6, image::Rgb([200, 40, 20]));
        img.save(&path).unwrap();
        let reader = ReadFileTool::new(root.path().to_owned());

        let output = reader
            .execute_rich(json!({ "path": "diagram.png" }))
            .await
            .unwrap();
        assert_eq!(output.images.len(), 1);
        assert_eq!(output.images[0].mime_type, "image/png");
        assert_eq!(output.images[0].width, Some(8));
        assert_eq!(output.images[0].height, Some(6));
        assert!(output.text.contains("attached as image input"));
    }
}
