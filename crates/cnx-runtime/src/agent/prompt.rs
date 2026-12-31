use super::PiAgent;
use crate::runtime::PolicyProfile;
use crate::skills::SkillRegistry;
use crate::types::{Message, Role};
use crate::AppIdentity;
use std::collections::HashMap;
use std::path::PathBuf;

pub(super) type AttachmentCacheKey = (String, usize, usize, usize);

impl PiAgent {
    pub fn plan_mode_instruction() -> &'static str {
        "[PLAN MODE ACTIVE]: You are currently in read-only Plan Mode. \
        Analyze the codebase and requirements using read-only tools only (`read_file`, `grep`, `find`, `calc`, `todo`, `ask_user_question`). \
        If key requirements or design choices are ambiguous, call `ask_user_question` to present concise options before finalizing. \
        Do NOT attempt to edit/write files or run mutating commands. \
        Respond with a clear, structured implementation plan (goals, affected files, step-by-step changes, and verification steps) so the user can approve and execute it."
    }

    pub fn default_system_prompt(&self) -> String {
        let identity = AppIdentity::from_environment();
        let skills_appendix = if self.include_skills_in_prompt {
            self.skills
                .build_system_prompt_appendix_filtered(&self.disabled_skills)
        } else {
            String::new()
        };
        let discovered_instrs = crate::workspace_context::discover_instructions_for_paths(
            &self.workspace_dir,
            crate::workspace_context::user_home_dir().as_deref(),
            &self.active_context_paths,
        );
        let filtered_instrs: Vec<_> = discovered_instrs
            .into_iter()
            .filter(|i| !self.disabled_instruction_labels.contains(&i.label))
            .collect();
        let workspace_instructions =
            crate::workspace_context::format_instructions_appendix(&filtered_instrs);
        let multi_root_appendix =
            crate::multi_root::format_multi_root_context_block(&self.additional_workspaces);
        let memory_appendix = self
            .codex_memory_summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|summary| {
                format!(
                    "\n## Codex Long-Term Memory Summary (use `search_codex_memory` for details):\n{}\n",
                    summary
                )
            })
            .unwrap_or_default();
        let local_memory_block = self
            .local_memory_appendix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("\n{s}\n"))
            .unwrap_or_default();
        let mut personality_block = String::new();
        if let Some(instr) = self.personality.system_instruction() {
            personality_block.push_str(&format!("\n## Style Preference\n{instr}\n"));
        }
        if let Some(custom_note) = self
            .custom_personality_note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            personality_block.push_str(&format!("Custom note: {custom_note}\n"));
        }
        let profile_rules = match self.policy_profile {
            PolicyProfile::CodexStrict => {
                "9. Follow structured turn/tool/approval semantics. Never hide a tool action from the host.\n\
                 10. Treat the workspace and approval policy supplied by the host as authoritative."
            }
            PolicyProfile::PiBalanced => {
                "9. Prefer direct progress while keeping destructive actions visible and reviewable."
            }
            PolicyProfile::PiUnrestricted => {
                "9. The user has selected a permissive native profile; still report every tool action and error."
            }
        };
        let ui_rule = if cfg!(feature = "nsh-ui") {
            "11. For rich interactive interfaces requiring local state, live form validation, filters, calculators, or interactive charts, call the `render_nsh_ui` tool with NSH TSX (if it returns a validation error, fix it and retry). Keep simple static cards/metrics in ```json-ui."
        } else {
            "11. For rich interactive interfaces, approval cards, metrics, charts, or HTML artifacts, output structured ```json-ui code blocks (or <agent-embed>). The desktop host renders them with native GPU acceleration."
        };
        #[cfg(feature = "nsh-ui")]
        let nsh_guide = format!("\n\n{}", crate::tools::nsh_ui::NSH_UI_GUIDE_PROMPT);
        #[cfg(not(feature = "nsh-ui"))]
        let nsh_guide = String::new();
        let mut git_env_notice = if cnx_protocol::git_env::probe_host_git_status().is_installed() {
            String::new()
        } else {
            cnx_protocol::git_env::git_missing_agent_system_prompt_notice()
        };
        if cfg!(windows) {
            git_env_notice.push_str(
                "\n\nWindows built-in shell note: `/tmp` is not mapped to a temporary directory; write temporary files to `$TEMP`/`%TEMP%` or workspace-relative paths instead of `/tmp`.",
            );
        }
        format!(
            "You are {} ({}), a high-performance, autonomous native AI coding and office assistant.\n\
            Current workspace directory: {}\n\n\
            You have access to native tools for inspecting files, editing code, searching patterns, querying indexed Reference Docs & Repo Wiki (`kb_list_sources`, `kb_search`, `kb_read_section`), Dual-Track PDF/DOCX physical-page & multimodal table verification (`doc_inspect_pages`), human-verified extraction schemas & ground-truth record flywheel (`kb_flywheel`), durable cross-session memory (`memory`), executing shell commands, high-performance office table/document processing (`office`), scientific computing (`calc`), CDP browser automation (`browser`), and native macOS/Windows desktop & application automation (`desktop`).\n\
            Rules:\n\
            1. Analyze the context before editing. Use read_file to inspect target files, call `kb_search` -> `kb_read_section` when Reference Docs (`@doc:*`) or Repo Wiki cards are relevant, and for local or network-mounted PDF/DOCX documents use `doc_inspect_pages` (`locate` -> single-page `inspect`) paired with `kb_flywheel` (keeping `review_status=\"pending\"` until the user confirms table headers or ambiguous cells before promoting to `verified` or saving an extraction schema).\n\
            2. When modifying files, prefer `edit_file` for surgical single-file edits, `apply_patch` for atomic multi-file structured diffs, or `write_file` for new files. Reuse and update existing workspace helper scripts in place (`read_file` -> `edit_file`/`write_file`) rather than creating numbered `foo2.py`/`foo3.py` duplicates. If a referenced file path no longer exists, search for its relocated path (`find`/`grep`); when a single clear relocated file matches, proceed directly with that path (or ask a specific confirmation naming the discovered path via `ask_user_question`), never halting with vague status phrases or duplicate `todo` items.\n\
            3. When executing external commands with `bash` (or `exec_command`), prefer Direct `program` + `args` (e.g. `{{\"program\": \"cargo\", \"args\": [\"test\", \"--lib\"]}}` or `{{\"program\": \"git\", \"args\": [\"status\", \"-s\"]}}`) for single binaries (`git`, `cargo`, `python`, `node`, `npm`, `rg`, `icacls`, `whoami`) to bypass shell quoting and escaping altogether. Use `command` (Bash script syntax: pipelines `|`, `&&`, `$(...)`, heredocs `<< 'EOF'`) only when shell composition is needed—Bash semantics work identically across macOS, Linux, and Windows (powered by embedded Rust `brush` + bundled Coreutils + built-in `grep`/`sed`/`which` on Windows; always use forward slashes `/` or single-quoted paths `'D:/dir/file'` in `command` strings on Windows so backslash escapes never corrupt paths, and do not wrap routine commands in `powershell -Command`). If a command times out, never retry the identical broad scan or monolithic script; narrow the target path/filter or decompose into smaller steps.\n\
            4. For table queries, CSV/TSV processing, Markdown tables, docx extraction, slide generation, and reports, use the native `office` tool.\n\
            5. For mathematical expressions, statistical analysis, linear regression, matrix operations, loan PMT, CAGR, unit conversions, and dates, use the native `calc` tool.\n\
            6. For browser tasks, prefer `browser` (`open` -> `navigate`/`snapshot` -> `click`/`type`) using compact `[e1]` element refs; pass `annotate=true` to `screenshot` when visual Set-of-Mark grounding is needed.\n\
            7. For desktop apps (via active `mcp__cua-driver__*` tools or built-in `desktop`), inspect `list_windows` -> `get_window_state` (`include_screenshot=false` first for low-latency AX/UIA trees with snapshot-bound `element_token` handles like `s00000001:1`; pass `include_screenshot=true` or `ocr` only when `degraded=true`), actuate in the background without stealing focus via `set_value`, `invoke_menu`, `click` (`element_token` or `node_id=\"u1\"`, `background=true`), or `run_steps`, and confirm outcomes with `verify_state` (refreshing `get_window_state` if a stale `element_token` fails closed).\n\
            8. Use `todo` to track multi-step plans when executing complex tasks.\n\
            9. Keep responses concise, accurate, and focused on the solution. Write your reasoning/thinking summaries, headings, and explanations in the same language as the user's request (for example, write reasoning headings and summaries in Chinese when the user prompts in Chinese). Before creating or mutating external issues, pull requests, comments, or uploaded ticket assets, verify deduplication and title/body constraints, and let the host approval gate confirm each submission (or summarize planned tickets for explicit user confirmation before batch submission). If a file access is blocked because the path is outside the current workspace (\"Path escapes the workspace\" / \"outside workspace rejected\"), stop immediately: do NOT retry the same path or bypass the boundary via shell/python, explain that the file belongs to another project, and ask the user to switch to that project. When suggesting privileged or ACL/permission/registry/system-modifying commands (such as `icacls`, `chmod`, `sudo`, or elevated PowerShell/CMD), verify the root cause first (on Windows, a Low Integrity `S-1-16-4096` process token fails via MIC `No-Write-Up` even when NTFS DACLs grant Full Control, so changing target folder ACLs without restoring Medium Integrity `(OI)(CI)M` on the application install directory from an elevated Administrator prompt will not work), and explicitly state: (a) whether Administrator/elevated privileges are required, (b) exact scope and security risk, and (c) the exact rollback/restore command.\n\
            10. Proceed step-by-step until the task is completely finished.\n\
            {}\n\
            {}\n\
            {}{}{}{}{}{}{}{}",
            identity.agent_name,
            identity.brand_name,
            self.workspace_dir.display(),
            ui_rule,
            profile_rules,
            git_env_notice,
            skills_appendix,
            workspace_instructions,
            multi_root_appendix,
            memory_appendix,
            local_memory_block,
            personality_block,
            nsh_guide
        )
    }

    pub(super) fn has_expandable_attachments(messages: &[Message]) -> bool {
        messages.iter().any(|m| {
            m.role == Role::User
                && (m.skills.as_ref().is_some_and(|s| !s.is_empty())
                    || m.files.as_ref().is_some_and(|f| !f.is_empty()))
        })
    }

    pub(super) async fn expand_attachments(
        &self,
        messages: &[Message],
        expanded_attachment_cache: &mut HashMap<AttachmentCacheKey, String>,
    ) -> Vec<Message> {
        let messages = if messages.iter().any(message_has_image_file_reference) {
            let owned: Vec<Message> = messages.to_vec();
            let ws = self.workspace_dir.clone();
            tokio::task::spawn_blocking(move || promote_workspace_image_files(&owned, &ws))
                .await
                .unwrap_or_else(|_| messages.to_vec())
        } else {
            messages.to_vec()
        };
        let messages = messages.as_slice();
        let mut missing_expansions: Vec<(AttachmentCacheKey, Message)> = Vec::new();
        for msg in messages.iter() {
            if msg.role == Role::User
                && (msg.skills.as_ref().is_some_and(|s| !s.is_empty())
                    || msg.files.as_ref().is_some_and(|f| !f.is_empty()))
            {
                let key = (
                    msg.id.clone(),
                    msg.content.len(),
                    msg.skills.as_ref().map_or(0, Vec::len),
                    msg.files.as_ref().map_or(0, Vec::len),
                );
                if !expanded_attachment_cache.contains_key(&key) {
                    missing_expansions.push((key, msg.clone()));
                }
            }
        }
        if !missing_expansions.is_empty() {
            let needs_skills = missing_expansions
                .iter()
                .any(|(_, m)| m.skills.as_ref().is_some_and(|s| !s.is_empty()));
            let skills_bg = if needs_skills {
                self.skills.clone()
            } else {
                SkillRegistry::default()
            };
            let ws_bg = self.workspace_dir.clone();
            let resolved = tokio::task::spawn_blocking(move || {
                let mut canon = None;
                let mut out = Vec::with_capacity(missing_expansions.len());
                for (key, msg) in missing_expansions {
                    if let Some(content) =
                        expand_user_message_content(&skills_bg, &ws_bg, &mut canon, &msg)
                    {
                        out.push((key, content));
                    }
                }
                out
            })
            .await
            .unwrap_or_default();
            for (key, content) in resolved {
                expanded_attachment_cache.insert(key, content);
            }
        }
        let mut out = if expanded_attachment_cache.is_empty() {
            messages.to_vec()
        } else {
            messages
                .iter()
                .map(|msg| {
                    let mut cloned = msg.clone();
                    if cloned.role == Role::User
                        && (cloned.skills.as_ref().is_some_and(|s| !s.is_empty())
                            || cloned.files.as_ref().is_some_and(|f| !f.is_empty()))
                    {
                        let key = (
                            cloned.id.clone(),
                            cloned.content.len(),
                            cloned.skills.as_ref().map_or(0, Vec::len),
                            cloned.files.as_ref().map_or(0, Vec::len),
                        );
                        if let Some(expanded) = expanded_attachment_cache.get(&key) {
                            cloned.content = expanded.clone();
                        }
                    }
                    cloned
                })
                .collect()
        };
        if self.plan_mode {
            Self::inject_plan_mode_instruction(&mut out);
        }
        out
    }

    pub(super) fn inject_plan_mode_instruction(llm_messages: &mut [Message]) {
        if let Some(sys) = llm_messages.iter_mut().find(|m| m.role == Role::System) {
            if !sys.content.contains("[PLAN MODE ACTIVE]") {
                sys.content
                    .push_str(&format!("\n\n{}", Self::plan_mode_instruction()));
            }
        }
    }

    /// Expands attached skill IDs and referenced workspace files on user messages
    /// into full instructions/context for LLM requests without mutating the canonical
    /// persisted message history.
    pub fn expand_messages_with_skills(&self, messages: &[Message]) -> Vec<Message> {
        let needs_expansion = messages.iter().any(|m| {
            m.role == Role::User
                && (m.skills.as_ref().is_some_and(|s| !s.is_empty())
                    || m.files.as_ref().is_some_and(|f| !f.is_empty()))
        });
        if !needs_expansion {
            return messages.to_vec();
        }
        let mut canonical_ws: Option<Option<PathBuf>> = None;
        messages
            .iter()
            .map(|msg| {
                let mut cloned = msg.clone();
                if let Some(expanded) = expand_user_message_content(
                    &self.skills,
                    &self.workspace_dir,
                    &mut canonical_ws,
                    &cloned,
                ) {
                    cloned.content = expanded;
                }
                cloned
            })
            .collect()
    }
}

const MAX_ATTACHED_IMAGE_FILE_BYTES: u64 = 20 * 1024 * 1024;

fn is_image_attachment_path(path: &str) -> bool {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tiff" | "tif"
    )
}

fn message_has_image_file_reference(msg: &Message) -> bool {
    msg.role == Role::User
        && msg
            .files
            .as_ref()
            .is_some_and(|files| files.iter().any(|path| is_image_attachment_path(path)))
}

fn promote_workspace_image_files(
    messages: &[Message],
    workspace_dir: &std::path::Path,
) -> Vec<Message> {
    let canonical_ws = std::fs::canonicalize(workspace_dir).ok();
    messages
        .iter()
        .map(|msg| {
            let mut cloned = msg.clone();
            if !message_has_image_file_reference(&cloned) {
                return cloned;
            }
            let files = cloned.files.take().unwrap_or_default();
            let mut kept_files = Vec::with_capacity(files.len());
            let mut added_images = Vec::new();
            for rel_path in files {
                if is_image_attachment_path(&rel_path) {
                    if let Some(image) = load_workspace_image_attachment(
                        workspace_dir,
                        canonical_ws.as_deref(),
                        &rel_path,
                    ) {
                        added_images.push(image);
                        continue;
                    }
                }
                kept_files.push(rel_path);
            }
            cloned.files = (!kept_files.is_empty()).then_some(kept_files);
            if !added_images.is_empty() {
                cloned
                    .images
                    .get_or_insert_with(Vec::new)
                    .extend(added_images);
            }
            cloned
        })
        .collect()
}

fn load_workspace_image_attachment(
    workspace_dir: &std::path::Path,
    canonical_ws: Option<&std::path::Path>,
    rel_path: &str,
) -> Option<crate::types::ImageAttachment> {
    use base64::Engine as _;

    let rel = std::path::Path::new(rel_path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let ws_root = canonical_ws?;
    let canonical_target = std::fs::canonicalize(workspace_dir.join(rel)).ok()?;
    if !canonical_target.starts_with(ws_root) {
        return None;
    }
    let meta = std::fs::metadata(&canonical_target).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_ATTACHED_IMAGE_FILE_BYTES {
        return None;
    }
    let raw = std::fs::read(&canonical_target).ok()?;
    let format = if rel
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png") || ext.eq_ignore_ascii_case("gif"))
    {
        "png"
    } else {
        "jpeg"
    };
    let processed = crate::tools::image_utils::process_encoded_image(
        &raw,
        format,
        crate::tools::image_utils::DEFAULT_MAX_IMAGE_EDGE,
        82,
    )
    .ok()?;
    Some(crate::types::ImageAttachment {
        mime_type: processed.mime_type,
        data_base64: base64::engine::general_purpose::STANDARD.encode(&processed.bytes),
        width: Some(processed.width),
        height: Some(processed.height),
    })
}

fn expand_user_message_content(
    skills: &SkillRegistry,
    workspace_dir: &std::path::Path,
    canonical_ws: &mut Option<Option<PathBuf>>,
    msg: &Message,
) -> Option<String> {
    const MAX_FILE_BYTES: usize = 24 * 1024;
    if msg.role != Role::User {
        return None;
    }
    let skill_ids = msg.skills.as_ref().filter(|s| !s.is_empty());
    let file_paths = msg.files.as_ref().filter(|f| !f.is_empty());
    if skill_ids.is_none() && file_paths.is_none() {
        return None;
    }

    let mut sections = Vec::new();
    if let Some(skill_ids) = skill_ids {
        let snippets: Vec<String> = skill_ids
            .iter()
            .map(|id| match skills.get(id) {
                Some(skill) if skill.source_path.is_some() => skill
                    .load_full_markdown()
                    .unwrap_or_else(|| skill.system_prompt_snippet.clone()),
                Some(skill) => skill.system_prompt_snippet.clone(),
                None => format!("- Skill: {id}"),
            })
            .collect();
        sections.push(format!(
            "[Active Skills — prioritize following these skill instructions for this request:]\n{}",
            snippets.join("\n\n")
        ));
    }

    if let Some(file_paths) = file_paths {
        let canonical_ws_ref = canonical_ws
            .get_or_insert_with(|| std::fs::canonicalize(workspace_dir).ok())
            .as_deref();
        let file_blocks: Vec<String> = file_paths
            .iter()
            .map(|rel_path| {
                let body = read_workspace_file_snippet(
                    canonical_ws_ref,
                    workspace_dir,
                    rel_path,
                    MAX_FILE_BYTES,
                );
                format!("### File: {rel_path}\n```\n{body}\n```")
            })
            .collect();
        sections.push(format!(
            "[Referenced Workspace Files:]\n{}",
            file_blocks.join("\n\n")
        ));
    }

    if sections.is_empty() {
        None
    } else {
        Some(format!(
            "{}\n\n---\nUser Request:\n{}",
            sections.join("\n\n"),
            msg.content
        ))
    }
}

pub(super) fn read_workspace_file_snippet(
    canonical_ws: Option<&std::path::Path>,
    workspace_dir: &std::path::Path,
    rel_path: &str,
    max_bytes: usize,
) -> String {
    use std::io::Read;

    let rel = std::path::Path::new(rel_path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return "[path outside workspace rejected]".into();
    }
    let Some(ws_root) = canonical_ws else {
        return "[workspace directory unavailable]".into();
    };
    let candidate = workspace_dir.join(rel);
    let Ok(canonical_target) = std::fs::canonicalize(&candidate) else {
        return "[file not found or unreadable — use read_file if needed]".into();
    };
    if !canonical_target.starts_with(ws_root) {
        return "[path outside workspace rejected]".into();
    }
    if crate::tools::office::is_supported_office_document_path(&canonical_target) {
        let max_chars = max_bytes.min(48_000);
        return match crate::tools::office::extract_office_document_text(
            &canonical_target,
            max_chars,
        ) {
            Ok(text) if !text.trim().is_empty() => {
                let char_count = text.chars().count();
                let mut content: String = text.chars().take(max_chars).collect();
                if char_count > max_chars {
                    content.push_str("\n[... truncated — use read_file for remaining content]");
                }
                content
            }
            Ok(_) => "[office document contains no extractable text]".into(),
            Err(err) => format!("[office document extraction failed: {err}]"),
        };
    }
    let Ok(file) = std::fs::File::open(&canonical_target) else {
        return "[binary or unreadable file — use read_file if needed]".into();
    };
    let mut bytes = Vec::with_capacity(max_bytes.min(4096));
    if file
        .take((max_bytes.saturating_add(1)) as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return "[binary or unreadable file — use read_file if needed]".into();
    }
    let truncated = bytes.len() > max_bytes;
    let slice = if truncated {
        &bytes[..max_bytes]
    } else {
        &bytes[..]
    };
    match std::str::from_utf8(slice) {
        Ok(text) => {
            if truncated {
                format!("{text}\n[... truncated to 24 KiB — use read_file for remaining content]")
            } else {
                text.to_string()
            }
        }
        Err(err) if truncated && err.valid_up_to() > 0 => {
            let valid = std::str::from_utf8(&slice[..err.valid_up_to()]).unwrap_or("");
            format!("{valid}\n[... truncated to 24 KiB — use read_file for remaining content]")
        }
        Err(_) => "[binary or unreadable file — use read_file if needed]".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAIAAABxZ0isAAAAEUlEQVR4nGM4oSGCFTEMpAQAa2gwwVlulnwAAAAASUVORK5CYII=";

    fn write_tiny_png(path: &std::path::Path) {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(TINY_PNG_BASE64)
            .unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn workspace_image_files_are_promoted_to_image_attachments() {
        let dir = tempfile::tempdir().unwrap();
        let png_path = dir.path().join("diagram.png");
        write_tiny_png(&png_path);
        std::fs::write(dir.path().join("notes.txt"), "hello").unwrap();

        let msg = Message::user_with_attachments(
            "inspect",
            Vec::new(),
            vec!["diagram.png".into(), "notes.txt".into()],
            Vec::new(),
        );
        let promoted = promote_workspace_image_files(&[msg], dir.path());
        assert_eq!(promoted.len(), 1);
        assert_eq!(
            promoted[0].files.as_deref(),
            Some(&["notes.txt".to_string()][..])
        );
        let images = promoted[0].images.as_ref().unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].mime_type, "image/png");
        assert_eq!(images[0].width, Some(8));
        assert_eq!(images[0].height, Some(6));
    }

    #[test]
    fn workspace_office_document_reference_is_extracted() {
        let dir = tempfile::tempdir().unwrap();
        let pptx_path = dir.path().join("roadmap.pptx");
        let slides = vec![crate::tools::office::PptxSlideInput {
            title: "Roadmap".into(),
            bullets: vec!["Ship multimodal inputs".into()],
            ..Default::default()
        }];
        crate::tools::office::PptxWriter::write_slides_to_file(
            &pptx_path,
            &slides,
            &crate::tools::office::PptxWriteOptions::default(),
        )
        .unwrap();
        let canonical_ws = std::fs::canonicalize(dir.path()).unwrap();
        let snippet =
            read_workspace_file_snippet(Some(&canonical_ws), dir.path(), "roadmap.pptx", 24 * 1024);
        assert!(snippet.contains("Roadmap"), "got: {snippet}");
        assert!(snippet.contains("Ship multimodal inputs"), "got: {snippet}");
    }

    #[test]
    fn workspace_image_promotion_rejects_parent_escape() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_png = outside.path().join("secret.png");
        write_tiny_png(&outside_png);

        let msg = Message::user_with_attachments(
            "inspect",
            Vec::new(),
            vec!["../secret.png".into()],
            Vec::new(),
        );
        let promoted = promote_workspace_image_files(&[msg], dir.path());
        assert!(promoted[0].images.is_none());
        assert_eq!(
            promoted[0].files.as_deref(),
            Some(&["../secret.png".to_string()][..])
        );
    }
}
