//! Cross-tool importer for Claude Code sessions (`~/.claude/projects/*.jsonl`),
//! Claude custom slash commands (`~/.claude/commands/*.md`), Agent Skills (`SKILL.md`),
//! project instruction files (`CLAUDE.md`, `.cursorrules`, `.cursor/rules/*.mdc`),
//! and Claude/Cursor MCP configs.

use cnx_mcp::{parse_mcp_json, McpServerConfig};
use cnx_protocol::session::Session;
use cnx_protocol::types::{EngineKind, Message, SessionSource};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossImportScope {
    All,
    Codex,
    Claude,
    Cursor,
}

impl CrossImportScope {
    pub fn from_arg(raw: Option<&str>) -> Option<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None => Some(Self::All),
            Some(s) if s.eq_ignore_ascii_case("all") => Some(Self::All),
            Some(s) if s.eq_ignore_ascii_case("codex") => Some(Self::Codex),
            Some(s)
                if s.eq_ignore_ascii_case("claude")
                    || s.eq_ignore_ascii_case("claude-code")
                    || s.eq_ignore_ascii_case("claudecode") =>
            {
                Some(Self::Claude)
            }
            Some(s) if s.eq_ignore_ascii_case("cursor") => Some(Self::Cursor),
            Some(_) => None,
        }
    }

    pub fn includes_claude(self) -> bool {
        matches!(self, Self::All | Self::Claude)
    }

    pub fn includes_cursor(self) -> bool {
        matches!(self, Self::All | Self::Cursor)
    }

    pub fn includes_codex(self) -> bool {
        matches!(self, Self::All | Self::Codex)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPromptCommand {
    pub name: String,
    pub description: String,
    pub body: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedSkillFile {
    pub slug: String,
    pub content: String,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
pub struct CrossToolImportSummary {
    pub claude_sessions: Vec<Session>,
    pub mcp_servers: Vec<McpServerConfig>,
    pub prompt_commands: Vec<ImportedPromptCommand>,
    pub skill_files: Vec<ImportedSkillFile>,
    pub instruction_files: Vec<String>,
}

fn extract_claude_content_text(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|it| {
                let kind = it.get("type").and_then(Value::as_str).unwrap_or("");
                if kind == "text" {
                    it.get("text").and_then(Value::as_str).map(str::to_string)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn read_non_symlink_utf8_prefix(path: &Path, max_bytes: usize) -> Option<String> {
    use std::io::Read as _;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(max_bytes).min(64 * 1024));
    (&mut file)
        .take(max_bytes as u64)
        .read_to_end(&mut buf)
        .ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn sanitize_slug(raw: &str) -> String {
    let s: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    s.trim_matches('-').to_string()
}

/// Discovers and converts Claude Code JSONL transcripts under `claude_home/projects/`.
pub fn discover_claude_code_sessions(claude_home: &Path, limit: usize) -> Vec<Session> {
    const MAX_JSONL_SCAN: usize = 500;
    const MAX_JSONL_BYTES: usize = 8 * 1024 * 1024;
    let projects_dir = claude_home.join("projects");
    let Ok(pdir_meta) = std::fs::symlink_metadata(&projects_dir) else {
        return Vec::new();
    };
    if pdir_meta.file_type().is_symlink() || !pdir_meta.is_dir() {
        return Vec::new();
    }
    let mut jsonl_files: Vec<PathBuf> = Vec::new();
    if let Ok(proj_entries) = std::fs::read_dir(&projects_dir) {
        for proj in proj_entries.flatten() {
            if jsonl_files.len() >= MAX_JSONL_SCAN {
                break;
            }
            let p = proj.path();
            if proj
                .file_type()
                .map(|ft| ft.is_symlink() || !ft.is_dir())
                .unwrap_or(true)
            {
                continue;
            }
            if let Ok(files) = std::fs::read_dir(&p) {
                for f in files.flatten() {
                    if jsonl_files.len() >= MAX_JSONL_SCAN {
                        break;
                    }
                    if f.file_type()
                        .map(|ft| ft.is_symlink() || !ft.is_file())
                        .unwrap_or(true)
                    {
                        continue;
                    }
                    let fp = f.path();
                    if fp.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                        jsonl_files.push(fp);
                    }
                }
            }
        }
    }
    jsonl_files.sort_by_key(|p| {
        std::fs::symlink_metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .map(std::cmp::Reverse)
    });

    let mut sessions = Vec::new();
    for file in jsonl_files.into_iter().take(limit) {
        let Some(raw) = read_non_symlink_utf8_prefix(&file, MAX_JSONL_BYTES) else {
            continue;
        };
        let fallback_id = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("claude-import")
            .to_string();
        let mut session_id = format!("claude-{fallback_id}");
        let mut title = String::new();
        let mut msgs: Vec<Message> = Vec::new();

        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if let Some(sid) = v.get("sessionId").and_then(Value::as_str) {
                if !sid.trim().is_empty() {
                    session_id = format!("claude-{}", sid.trim());
                }
            }
            let entry_type = v.get("type").and_then(Value::as_str).unwrap_or("");
            let msg_obj = v.get("message").unwrap_or(&v);
            let content_val = msg_obj.get("content").unwrap_or(&Value::Null);
            let text = extract_claude_content_text(content_val).trim().to_string();
            if text.is_empty() {
                continue;
            }
            match entry_type {
                "user" => {
                    if title.is_empty() {
                        title = text.chars().take(48).collect();
                    }
                    msgs.push(Message::user(text));
                }
                "assistant" => {
                    msgs.push(Message::assistant(text));
                }
                _ => {}
            }
        }
        if msgs.is_empty() {
            continue;
        }
        let mut s = Session::new(
            session_id,
            if title.is_empty() {
                format!("Claude Code ({fallback_id})")
            } else {
                title
            },
        );
        s.engine = EngineKind::PiNative;
        s.source = SessionSource::Pi;
        s.messages = msgs;
        sessions.push(s);
    }
    sessions
}

/// Discovers Claude Code custom slash command Markdown templates (`commands/*.md`).
pub fn discover_claude_commands(home: &Path, workspace: &Path) -> Vec<ImportedPromptCommand> {
    const MAX_CMD_BYTES: usize = 128 * 1024;
    let dirs = [
        (None, home.join(".claude").join("commands"), "claude-global"),
        (
            Some(workspace),
            workspace.join(".claude").join("commands"),
            "claude-project",
        ),
    ];
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (ws_bound, dir, source_tag) in dirs {
        let Ok(meta) = std::fs::symlink_metadata(&dir) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries.into_iter().take(60) {
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let slug = sanitize_slug(stem);
            if slug.is_empty() || !seen.insert(slug.clone()) {
                continue;
            }
            let raw_opt = match ws_bound {
                Some(ws) => cnx_protocol::paths::read_contained_utf8(ws, &path, MAX_CMD_BYTES),
                None => read_non_symlink_utf8_prefix(&path, MAX_CMD_BYTES),
            };
            let Some(raw) = raw_opt else {
                continue;
            };
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            // Convert Claude `$ARGUMENTS` placeholder to Codex Native `{{args}}` variable syntax
            let body = trimmed.replace("$ARGUMENTS", "{{args}}");
            let first_heading = trimmed
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with("---"))
                .map(|l| l.trim_start_matches('#').trim())
                .unwrap_or("Imported Claude command");
            let description: String = first_heading.chars().take(80).collect();
            out.push(ImportedPromptCommand {
                name: slug,
                description,
                body,
                source: source_tag.to_string(),
            });
        }
    }
    out
}

/// Discovers Agent Skills (`skills/<slug>/SKILL.md`) from Claude Code and Cursor directories.
pub fn discover_cross_tool_skills(
    home: &Path,
    workspace: &Path,
    scope: CrossImportScope,
) -> Vec<ImportedSkillFile> {
    const MAX_SKILL_BYTES: usize = 256 * 1024;
    let mut roots: Vec<(Option<&Path>, PathBuf, &str)> = Vec::new();
    if scope.includes_claude() {
        roots.push((None, home.join(".claude").join("skills"), "claude-global"));
        roots.push((
            Some(workspace),
            workspace.join(".claude").join("skills"),
            "claude-project",
        ));
    }
    if scope.includes_cursor() {
        roots.push((None, home.join(".cursor").join("skills"), "cursor-global"));
        roots.push((
            Some(workspace),
            workspace.join(".cursor").join("skills"),
            "cursor-project",
        ));
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (ws_bound, root, source_tag) in roots {
        let Ok(meta) = std::fs::symlink_metadata(&root) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut subdirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        subdirs.sort();
        for sub in subdirs.into_iter().take(60) {
            let Ok(smeta) = std::fs::symlink_metadata(&sub) else {
                continue;
            };
            if smeta.file_type().is_symlink() || !smeta.is_dir() {
                continue;
            }
            let Some(dir_name) = sub.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let slug = sanitize_slug(dir_name);
            if slug.is_empty() || !seen.insert(slug.clone()) {
                continue;
            }
            let skill_md = sub.join("SKILL.md");
            let raw_opt = match ws_bound {
                Some(ws) => {
                    cnx_protocol::paths::read_contained_utf8(ws, &skill_md, MAX_SKILL_BYTES)
                }
                None => read_non_symlink_utf8_prefix(&skill_md, MAX_SKILL_BYTES),
            };
            if let Some(content) = raw_opt.filter(|c| !c.trim().is_empty()) {
                out.push(ImportedSkillFile {
                    slug,
                    content,
                    source: source_tag.to_string(),
                });
            }
        }
    }
    out
}

/// Discovers active instruction/rule files across Claude Code and Cursor so users see what is active.
pub fn discover_cross_tool_instruction_files(
    home: &Path,
    workspace: &Path,
    scope: CrossImportScope,
) -> Vec<String> {
    let mut found = Vec::new();
    if scope.includes_claude() {
        for (label, path) in [
            (
                "~/.claude/CLAUDE.md",
                home.join(".claude").join("CLAUDE.md"),
            ),
            ("CLAUDE.md", workspace.join("CLAUDE.md")),
            (
                ".claude/CLAUDE.md",
                workspace.join(".claude").join("CLAUDE.md"),
            ),
        ] {
            if std::fs::symlink_metadata(&path)
                .map(|m| !m.file_type().is_symlink() && m.is_file())
                .unwrap_or(false)
            {
                found.push(label.to_string());
            }
        }
    }
    if scope.includes_cursor() {
        if std::fs::symlink_metadata(workspace.join(".cursorrules"))
            .map(|m| !m.file_type().is_symlink() && m.is_file())
            .unwrap_or(false)
        {
            found.push(".cursorrules".to_string());
        }
        let rules_dir = workspace.join(".cursor").join("rules");
        if let Ok(rd) = std::fs::read_dir(&rules_dir) {
            let mut mdc_count = 0usize;
            for entry in rd.flatten() {
                if entry
                    .file_type()
                    .map(|ft| !ft.is_symlink() && ft.is_file())
                    .unwrap_or(false)
                    && matches!(
                        entry.path().extension().and_then(|e| e.to_str()),
                        Some("mdc" | "md")
                    )
                {
                    mdc_count += 1;
                }
            }
            if mdc_count > 0 {
                found.push(format!(".cursor/rules/*.mdc ({mdc_count})"));
            }
        }
    }
    found
}

/// Discovers MCP server configurations from Claude (`~/.claude.json`, `.mcp.json`) and Cursor (`.cursor/mcp.json`).
pub fn discover_cross_tool_mcp_servers_scoped(
    home: &Path,
    workspace: &Path,
    scope: CrossImportScope,
) -> Vec<McpServerConfig> {
    const MAX_MCP_JSON_BYTES: usize = 1024 * 1024;
    let mut candidates: Vec<(Option<&Path>, PathBuf, &str)> = Vec::new();
    if scope.includes_claude() {
        candidates.push((None, home.join(".claude.json"), "claude-code"));
        candidates.push((
            Some(workspace),
            workspace.join(".mcp.json"),
            "claude-project",
        ));
    }
    if scope.includes_cursor() {
        candidates.push((None, home.join(".cursor").join("mcp.json"), "cursor-global"));
        candidates.push((
            Some(workspace),
            workspace.join(".cursor").join("mcp.json"),
            "cursor-project",
        ));
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (ws_boundary, path, tag) in candidates {
        let raw_opt = match ws_boundary {
            Some(ws) => cnx_protocol::paths::read_contained_utf8(ws, &path, MAX_MCP_JSON_BYTES),
            None => read_non_symlink_utf8_prefix(&path, MAX_MCP_JSON_BYTES),
        };
        let Some(raw) = raw_opt else {
            continue;
        };
        let res = parse_mcp_json(&raw, Some(workspace), tag);
        for srv in res.servers {
            if seen.insert(srv.id.clone()) {
                out.push(srv);
            }
        }
    }
    out
}

pub fn discover_cross_tool_mcp_servers(home: &Path, workspace: &Path) -> Vec<McpServerConfig> {
    discover_cross_tool_mcp_servers_scoped(home, workspace, CrossImportScope::All)
}

pub fn discover_cross_tool_imports_scoped(
    home: &Path,
    workspace: &Path,
    scope: CrossImportScope,
) -> CrossToolImportSummary {
    CrossToolImportSummary {
        claude_sessions: if scope.includes_claude() {
            discover_claude_code_sessions(&home.join(".claude"), 30)
        } else {
            Vec::new()
        },
        mcp_servers: discover_cross_tool_mcp_servers_scoped(home, workspace, scope),
        prompt_commands: if scope.includes_claude() {
            discover_claude_commands(home, workspace)
        } else {
            Vec::new()
        },
        skill_files: discover_cross_tool_skills(home, workspace, scope),
        instruction_files: discover_cross_tool_instruction_files(home, workspace, scope),
    }
}

pub fn discover_all_cross_tool_imports(home: &Path, workspace: &Path) -> CrossToolImportSummary {
    discover_cross_tool_imports_scoped(home, workspace, CrossImportScope::All)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_claude_code_sessions_commands_skills_instructions_and_cursor_mcp() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("repo");
        let proj = home.join(".claude").join("projects").join("demo");
        let cmds = home.join(".claude").join("commands");
        let skills = home.join(".claude").join("skills").join("audit-deps");
        let rules = ws.join(".cursor").join("rules");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::create_dir_all(&cmds).unwrap();
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::create_dir_all(&rules).unwrap();

        let jsonl = r#"{"type":"user","sessionId":"s123","message":{"role":"user","content":"Audit cargo dependencies"}}
{"type":"assistant","sessionId":"s123","message":{"role":"assistant","content":[{"type":"text","text":"All dependencies look healthy."}]}}"#;
        std::fs::write(proj.join("s123.jsonl"), jsonl).unwrap();

        std::fs::write(
            cmds.join("fix-lint.md"),
            "# Fix Lint Warnings\nRun clippy on $ARGUMENTS and fix all warnings.",
        )
        .unwrap();
        std::fs::write(
            skills.join("SKILL.md"),
            "---\nname: audit-deps\ndescription: Audit Cargo dependencies\n---\nCheck Cargo.lock.",
        )
        .unwrap();
        std::fs::write(ws.join("CLAUDE.md"), "# Project Rules\nUse cargo test.").unwrap();
        std::fs::write(rules.join("rust.mdc"), "Always run clippy.").unwrap();

        std::fs::write(
            ws.join(".cursor").join("mcp.json"),
            r#"{"mcpServers":{"sqlite":{"command":"uvx","args":["mcp-server-sqlite"]}}}"#,
        )
        .unwrap();

        let summary = discover_all_cross_tool_imports(&home, &ws);
        assert_eq!(summary.claude_sessions.len(), 1);
        assert_eq!(summary.claude_sessions[0].id, "claude-s123");
        assert_eq!(summary.mcp_servers.len(), 1);
        assert_eq!(summary.mcp_servers[0].name, "sqlite");
        assert_eq!(summary.prompt_commands.len(), 1);
        assert_eq!(summary.prompt_commands[0].name, "fix-lint");
        assert!(summary.prompt_commands[0].body.contains("{{args}}"));
        assert_eq!(summary.skill_files.len(), 1);
        assert_eq!(summary.skill_files[0].slug, "audit-deps");
        assert!(summary.instruction_files.iter().any(|f| f == "CLAUDE.md"));
        assert!(summary
            .instruction_files
            .iter()
            .any(|f| f.starts_with(".cursor/rules/*.mdc")));

        let cursor_only = discover_cross_tool_imports_scoped(&home, &ws, CrossImportScope::Cursor);
        assert!(cursor_only.claude_sessions.is_empty());
        assert!(cursor_only.prompt_commands.is_empty());
        assert_eq!(cursor_only.mcp_servers.len(), 1);
    }
}
