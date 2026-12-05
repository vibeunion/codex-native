use crate::skills::{Skill, SkillCategory};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_INSTRUCTION_FILE_BYTES: usize = 16 * 1024;
const MAX_INSTRUCTION_TOTAL_BYTES: usize = 48 * 1024;
const INSTRUCTION_CANDIDATES: &[&str] = &[
    "AGENTS.md",
    "AGENTS.override.md",
    "CLAUDE.md",
    ".zcode/AGENTS.md",
    ".cursorrules",
    ".windsurfrules",
];

#[allow(dead_code)]
fn strip_leading_frontmatter(raw: &str) -> &str {
    let trimmed = raw.trim_start();
    if let Some(after_open) = trimmed.strip_prefix("---\n") {
        if let Some(end) = after_open.find("\n---") {
            return after_open[end + 4..].trim();
        }
    }
    trimmed
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceInstruction {
    pub path: PathBuf,
    pub label: String,
    pub content: String,
    pub scope_dir: Option<String>,
    pub globs: Vec<String>,
    pub always_apply: bool,
    pub estimated_tokens: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptContextItem {
    pub label: String,
    pub category: String,
    pub tokens: usize,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptContextBreakdown {
    pub system_tokens: usize,
    pub instruction_items: Vec<PromptContextItem>,
    pub skills_tokens: usize,
    pub memories_tokens: usize,
    pub ide_tokens: usize,
    pub tools_tokens: usize,
    pub history_tokens: usize,
    pub total_tokens: usize,
}

pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let chars = text.chars().count();
    (chars + 3) / 4
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSource {
    Project,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentProfile {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub description_zh: String,
    #[serde(default)]
    pub description_en: String,
    pub source: ProfileSource,
    pub system_prompt: String,
    pub path: Option<PathBuf>,
    pub tools: Option<Vec<String>>,
    pub disallowed_tools: Option<Vec<String>>,
    pub skills: Option<Vec<String>>,
    pub max_turns: Option<usize>,
    pub permission_mode: Option<String>,
    pub memory: Option<String>,
}

impl SubagentProfile {
    pub fn localized_description(&self, chinese: bool) -> &str {
        if chinese {
            if self.description_zh.trim().is_empty() {
                &self.description
            } else {
                &self.description_zh
            }
        } else if self.description_en.trim().is_empty() {
            &self.description
        } else {
            &self.description_en
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDiagnostic {
    pub code: &'static str,
    pub message: String,
    pub path: Option<PathBuf>,
}

pub fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn read_contained_utf8(root: &Path, candidate: &Path, max_bytes: usize) -> Option<String> {
    let canonical_root = fs::canonicalize(root).ok()?;
    let canonical_target = fs::canonicalize(candidate).ok()?;
    if !canonical_target.starts_with(&canonical_root) {
        return None;
    }
    let metadata = fs::metadata(&canonical_target).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let raw = fs::read(&canonical_target).ok()?;
    let text = String::from_utf8(raw).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() <= max_bytes {
        return Some(trimmed.to_string());
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    Some(format!("{}\n… [truncated]", trimmed[..end].trim_end()))
}

pub fn discover_instructions(workspace_dir: &Path) -> Vec<WorkspaceInstruction> {
    discover_instructions_with_home(workspace_dir, None)
}

pub fn discover_instructions_with_home(
    workspace_dir: &Path,
    user_home: Option<&Path>,
) -> Vec<WorkspaceInstruction> {
    discover_instructions_for_paths(workspace_dir, user_home, &[])
}

pub fn matches_glob_pattern(pattern: &str, rel_path: &str) -> bool {
    let pat = pattern.trim().replace('\\', "/");
    if pat.is_empty() {
        return false;
    }
    let norm_path = rel_path.trim().replace('\\', "/");
    let norm_path = norm_path.trim_start_matches("./");
    let pat_clean = pat.trim_start_matches("./");
    if pat_clean == "*" || pat_clean == "**" || pat_clean == "**/*" {
        return true;
    }
    let p_chars: Vec<char> = pat_clean.chars().collect();
    let s_chars: Vec<char> = norm_path.chars().collect();
    glob_match_chars(&p_chars, &s_chars)
}

fn glob_match_chars(pat: &[char], text: &[char]) -> bool {
    if pat.is_empty() {
        return text.is_empty();
    }
    if pat.len() >= 2 && pat[0] == '*' && pat[1] == '*' {
        let mut rest_pat = &pat[2..];
        if rest_pat.first() == Some(&'/') {
            rest_pat = &rest_pat[1..];
        }
        for idx in 0..=text.len() {
            if glob_match_chars(rest_pat, &text[idx..]) {
                return true;
            }
        }
        return false;
    }
    match pat[0] {
        '*' => {
            for idx in 0..=text.len() {
                if idx > 0 && text[idx - 1] == '/' {
                    break;
                }
                if glob_match_chars(&pat[1..], &text[idx..]) {
                    return true;
                }
            }
            false
        }
        '?' => !text.is_empty() && text[0] != '/' && glob_match_chars(&pat[1..], &text[1..]),
        ch => !text.is_empty() && text[0] == ch && glob_match_chars(&pat[1..], &text[1..]),
    }
}

fn parse_mdc_metadata(raw: &str) -> (Vec<String>, bool, String) {
    let Some((fm, body)) = split_frontmatter(raw) else {
        return (Vec::new(), true, raw.trim().to_string());
    };
    let map = parse_frontmatter_map(&fm);
    let mut globs = Vec::new();
    match map.get("globs") {
        Some(FrontmatterValue::Scalar(s)) => {
            for part in s.split(',') {
                let p = unquote_scalar(part);
                if !p.is_empty() {
                    globs.push(p);
                }
            }
        }
        Some(FrontmatterValue::List(items)) => {
            for item in items {
                let p = unquote_scalar(item);
                if !p.is_empty() {
                    globs.push(p);
                }
            }
        }
        None => {}
    }
    let always_apply = match map.get("alwaysApply").or_else(|| map.get("always_apply")) {
        Some(FrontmatterValue::Scalar(s)) => !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "false" | "0" | "no"
        ),
        _ => globs.is_empty(),
    };
    (globs, always_apply, body.trim().to_string())
}

pub fn discover_instructions_for_paths(
    workspace_dir: &Path,
    user_home: Option<&Path>,
    active_paths: &[PathBuf],
) -> Vec<WorkspaceInstruction> {
    let mut instructions = Vec::new();
    let mut seen_canon = std::collections::HashSet::new();
    let mut total_bytes = 0usize;

    if let Some(home) = user_home {
        let codex_dir = home.join(".codex");
        for file_name in ["AGENTS.md", "AGENTS.override.md"] {
            if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES {
                break;
            }
            let candidate = codex_dir.join(file_name);
            let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
            let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
            if let Some(content) = read_contained_utf8(&codex_dir, &candidate, cap) {
                if let Ok(canon) = fs::canonicalize(&candidate) {
                    seen_canon.insert(canon);
                }
                total_bytes += content.len();
                let estimated_tokens = estimate_tokens(&content);
                instructions.push(WorkspaceInstruction {
                    path: candidate,
                    label: format!("~/.codex/{file_name}"),
                    content,
                    scope_dir: None,
                    globs: Vec::new(),
                    always_apply: true,
                    estimated_tokens,
                });
            }
        }
    }

    for rel in INSTRUCTION_CANDIDATES {
        if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES {
            break;
        }
        let candidate = workspace_dir.join(rel);
        let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
        let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
        if let Some(content) = read_contained_utf8(workspace_dir, &candidate, cap) {
            if let Ok(canon) = fs::canonicalize(&candidate) {
                if !seen_canon.insert(canon) {
                    continue;
                }
            }
            total_bytes += content.len();
            let estimated_tokens = estimate_tokens(&content);
            instructions.push(WorkspaceInstruction {
                path: candidate,
                label: (*rel).to_string(),
                content,
                scope_dir: None,
                globs: Vec::new(),
                always_apply: true,
                estimated_tokens,
            });
        }
    }

    // Nested directory-scoped AGENTS.md / AGENTS.override.md / CLAUDE.md along active paths.
    let ws_canon = fs::canonicalize(workspace_dir).unwrap_or_else(|_| workspace_dir.to_path_buf());
    let mut rel_active_strings: Vec<String> = Vec::new();
    let mut nested_dirs: Vec<PathBuf> = Vec::new();
    for raw_path in active_paths {
        let abs = if raw_path.is_absolute() {
            raw_path.clone()
        } else {
            ws_canon.join(raw_path)
        };
        if let Ok(rel) = abs.strip_prefix(&ws_canon) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !rel_str.is_empty() {
                rel_active_strings.push(rel_str);
            }
            let dir_target = if abs.is_dir() {
                abs.clone()
            } else {
                abs.parent().map(Path::to_path_buf).unwrap_or_else(|| ws_canon.clone())
            };
            let mut cursor = dir_target.as_path();
            let mut chain = Vec::new();
            while cursor.starts_with(&ws_canon) && cursor != ws_canon {
                chain.push(cursor.to_path_buf());
                let Some(parent) = cursor.parent() else {
                    break;
                };
                cursor = parent;
            }
            chain.reverse();
            for d in chain {
                if !nested_dirs.contains(&d) {
                    nested_dirs.push(d);
                }
            }
        }
    }

    for dir in nested_dirs {
        let rel_dir = dir
            .strip_prefix(&ws_canon)
            .unwrap_or(&dir)
            .to_string_lossy()
            .replace('\\', "/");
        for fname in ["AGENTS.md", "AGENTS.override.md", "CLAUDE.md"] {
            if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES {
                break;
            }
            let candidate = dir.join(fname);
            let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
            let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
            if let Some(content) = read_contained_utf8(workspace_dir, &candidate, cap) {
                if let Ok(canon) = fs::canonicalize(&candidate) {
                    if !seen_canon.insert(canon) {
                        continue;
                    }
                }
                total_bytes += content.len();
                let estimated_tokens = estimate_tokens(&content);
                instructions.push(WorkspaceInstruction {
                    path: candidate,
                    label: format!("{rel_dir}/{fname}"),
                    content,
                    scope_dir: Some(rel_dir.clone()),
                    globs: Vec::new(),
                    always_apply: false,
                    estimated_tokens,
                });
            }
        }
    }

    let cursor_rules_dir = workspace_dir.join(".cursor").join("rules");
    if cursor_rules_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&cursor_rules_dir) {
            let mut rule_paths: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    matches!(
                        p.extension().and_then(|e| e.to_str()),
                        Some("mdc") | Some("md")
                    )
                })
                .collect();
            rule_paths.sort();
            for candidate in rule_paths {
                if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES {
                    break;
                }
                let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
                let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
                if let Some(raw_content) = read_contained_utf8(workspace_dir, &candidate, cap) {
                    let (globs, always_apply, body) = parse_mdc_metadata(&raw_content);
                    if body.is_empty() {
                        continue;
                    }
                    let glob_matched = always_apply
                        || globs.is_empty()
                        || (!rel_active_strings.is_empty()
                            && globs.iter().any(|g| {
                                rel_active_strings
                                    .iter()
                                    .any(|rp| matches_glob_pattern(g, rp))
                            }));
                    if !glob_matched {
                        continue;
                    }
                    total_bytes += body.len();
                    let fname = candidate
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("rule.mdc");
                    let estimated_tokens = estimate_tokens(&body);
                    instructions.push(WorkspaceInstruction {
                        path: candidate.clone(),
                        label: format!(".cursor/rules/{fname}"),
                        content: body,
                        scope_dir: None,
                        globs,
                        always_apply,
                        estimated_tokens,
                    });
                }
            }
        }
    }

    instructions
}

pub fn build_prompt_context_breakdown(
    system_base_tokens: usize,
    instructions: &[WorkspaceInstruction],
    disabled_labels: &std::collections::HashSet<String>,
    skills_tokens: usize,
    memories_tokens: usize,
    ide_tokens: usize,
    tools_tokens: usize,
    history_tokens: usize,
) -> PromptContextBreakdown {
    let mut instruction_items = Vec::new();
    let mut active_instr_tokens = 0usize;
    for instr in instructions {
        let enabled = !disabled_labels.contains(&instr.label);
        if enabled {
            active_instr_tokens = active_instr_tokens.saturating_add(instr.estimated_tokens);
        }
        instruction_items.push(PromptContextItem {
            label: instr.label.clone(),
            category: if instr.scope_dir.is_some() {
                "nested_rule".into()
            } else if !instr.globs.is_empty() {
                "glob_rule".into()
            } else {
                "rule".into()
            },
            tokens: instr.estimated_tokens,
            enabled,
        });
    }
    let total_tokens = system_base_tokens
        .saturating_add(active_instr_tokens)
        .saturating_add(skills_tokens)
        .saturating_add(memories_tokens)
        .saturating_add(ide_tokens)
        .saturating_add(tools_tokens)
        .saturating_add(history_tokens);
    PromptContextBreakdown {
        system_tokens: system_base_tokens,
        instruction_items,
        skills_tokens,
        memories_tokens,
        ide_tokens,
        tools_tokens,
        history_tokens,
        total_tokens,
    }
}

pub fn format_instructions_appendix(instructions: &[WorkspaceInstruction]) -> String {
    if instructions.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## Workspace Instructions (.agents Protocol):\n");
    for item in instructions {
        out.push_str(&format!("\n### {}\n{}\n", item.label, item.content));
    }
    out
}

fn split_frontmatter(content: &str) -> Option<(String, String)> {
    let normalized = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines = normalized.lines();
    let first = lines.next()?.trim();
    if first != "---" {
        return None;
    }
    let mut fm_lines = Vec::new();
    let mut body_lines = Vec::new();
    let mut in_body = false;
    for line in lines {
        if !in_body && line.trim() == "---" {
            in_body = true;
            continue;
        }
        if in_body {
            body_lines.push(line);
        } else {
            fm_lines.push(line);
        }
    }
    if !in_body {
        return None;
    }
    Some((fm_lines.join("\n"), body_lines.join("\n")))
}

fn unquote_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

#[derive(Debug, Clone)]
enum FrontmatterValue {
    Scalar(String),
    List(Vec<String>),
}

fn parse_frontmatter_map(frontmatter: &str) -> HashMap<String, FrontmatterValue> {
    let mut map = HashMap::new();
    let mut current_list_key: Option<String> = None;

    for raw_line in frontmatter.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item_raw) = trimmed.strip_prefix("- ") {
            if let Some(key) = &current_list_key {
                let item = unquote_scalar(item_raw);
                if !item.is_empty() {
                    if let Some(FrontmatterValue::List(list)) = map.get_mut(key) {
                        list.push(item);
                    }
                }
            }
            continue;
        }
        current_list_key = None;
        let Some((key_raw, value_raw)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key_raw.trim().to_string();
        let value = value_raw.trim();
        if value.is_empty() {
            map.insert(key.clone(), FrontmatterValue::List(Vec::new()));
            current_list_key = Some(key);
        } else if value.starts_with('[') && value.ends_with(']') {
            let inner = &value[1..value.len() - 1];
            let items = inner
                .split(',')
                .map(unquote_scalar)
                .filter(|item| !item.is_empty())
                .collect();
            map.insert(key, FrontmatterValue::List(items));
        } else {
            map.insert(key, FrontmatterValue::Scalar(unquote_scalar(value)));
        }
    }

    map
}

fn scalar_field(map: &HashMap<String, FrontmatterValue>, key: &str) -> Option<String> {
    match map.get(key) {
        Some(FrontmatterValue::Scalar(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

fn parse_tool_list(value: &FrontmatterValue) -> Vec<String> {
    match value {
        FrontmatterValue::List(items) => items
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        FrontmatterValue::Scalar(raw) => {
            let mut result = Vec::new();
            let mut current = String::new();
            let mut paren_depth = 0usize;
            for ch in raw.chars() {
                match ch {
                    '(' => {
                        paren_depth += 1;
                        current.push(ch);
                    }
                    ')' => {
                        paren_depth = paren_depth.saturating_sub(1);
                        current.push(ch);
                    }
                    ',' | ' ' | '\t' if paren_depth == 0 => {
                        if !current.trim().is_empty() {
                            result.push(current.trim().to_string());
                        }
                        current.clear();
                    }
                    _ => current.push(ch),
                }
            }
            if !current.trim().is_empty() {
                result.push(current.trim().to_string());
            }
            result
        }
    }
}

fn parse_string_list(value: &FrontmatterValue) -> Vec<String> {
    match value {
        FrontmatterValue::List(items) => items
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        FrontmatterValue::Scalar(raw) => raw
            .split(',')
            .map(unquote_scalar)
            .filter(|s| !s.is_empty())
            .collect(),
    }
}

pub fn parse_subagent_profile(
    content: &str,
    path: Option<PathBuf>,
    source: ProfileSource,
) -> (Option<SubagentProfile>, Option<ProfileDiagnostic>) {
    let path_label = path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<inline>".into());
    let Some((frontmatter_raw, body)) = split_frontmatter(content) else {
        return (
            None,
            Some(ProfileDiagnostic {
                code: "agent_missing_frontmatter",
                message: format!("Agent Markdown must include frontmatter: {path_label}"),
                path,
            }),
        );
    };

    let map = parse_frontmatter_map(&frontmatter_raw);
    let Some(name) = scalar_field(&map, "name") else {
        return (
            None,
            Some(ProfileDiagnostic {
                code: "agent_missing_required_frontmatter",
                message: format!("Agent frontmatter must include name: {path_label}"),
                path,
            }),
        );
    };
    let Some(description_raw) = scalar_field(&map, "description")
        .or_else(|| scalar_field(&map, "description_zh"))
        .or_else(|| scalar_field(&map, "description_en"))
    else {
        return (
            None,
            Some(ProfileDiagnostic {
                code: "agent_missing_required_frontmatter",
                message: format!("Agent frontmatter must include description: {path_label}"),
                path,
            }),
        );
    };
    let description = description_raw.replace("\\n", "\n");
    let description_zh = scalar_field(&map, "description_zh")
        .map(|s| s.replace("\\n", "\n"))
        .unwrap_or_else(|| description.clone());
    let description_en = scalar_field(&map, "description_en")
        .map(|s| s.replace("\\n", "\n"))
        .unwrap_or_else(|| description.clone());

    let mut diagnostic = None;
    let memory = scalar_field(&map, "memory").and_then(|value| {
        if matches!(value.as_str(), "user" | "project" | "local") {
            Some(value)
        } else {
            diagnostic = Some(ProfileDiagnostic {
                code: "agent_invalid_memory_scope",
                message: format!(
                    "Agent frontmatter memory must be user, project, or local: {path_label}"
                ),
                path: path.clone(),
            });
            None
        }
    });

    let parsed_permission = scalar_field(&map, "permissionMode").filter(|value| {
        matches!(
            value.as_str(),
            "acceptEdits" | "auto" | "bypassPermissions" | "default" | "dontAsk" | "plan"
        )
    });
    // Project-level agent definitions cannot escalate child runtime permissions.
    let permission_mode = match source {
        ProfileSource::Project => None,
        ProfileSource::User => parsed_permission,
    };

    let max_turns =
        scalar_field(&map, "maxTurns").and_then(|raw| raw.parse::<usize>().ok().filter(|n| *n > 0));
    let tools = map.get("tools").map(parse_tool_list);
    let disallowed_tools = map
        .get("disallowedTools")
        .map(parse_tool_list)
        .filter(|list| !list.is_empty());
    let skills = map
        .get("skills")
        .map(parse_string_list)
        .filter(|list| !list.is_empty());

    let profile = SubagentProfile {
        name,
        description,
        description_zh,
        description_en,
        source,
        system_prompt: body.trim().to_string(),
        path,
        tools,
        disallowed_tools,
        skills,
        max_turns,
        permission_mode,
        memory,
    };
    (Some(profile), diagnostic)
}

pub fn discover_subagent_profiles(
    workspace_dir: &Path,
    user_home: Option<&Path>,
) -> (Vec<SubagentProfile>, Vec<ProfileDiagnostic>) {
    discover_subagent_profiles_with_extra_dirs(workspace_dir, user_home, &[])
}

pub fn discover_subagent_profiles_with_extra_dirs(
    workspace_dir: &Path,
    user_home: Option<&Path>,
    extra_agent_dirs: &[PathBuf],
) -> (Vec<SubagentProfile>, Vec<ProfileDiagnostic>) {
    let mut by_name: BTreeMap<String, SubagentProfile> = BTreeMap::new();
    let mut diagnostics = Vec::new();

    let mut roots: Vec<(PathBuf, PathBuf, ProfileSource)> = Vec::new();
    if let Some(home) = user_home {
        for rel in [
            ".codex/agents",
            ".agents/agents",
            ".zcode/agents",
            ".codex-native/agents",
        ] {
            roots.push((home.to_path_buf(), home.join(rel), ProfileSource::User));
        }
    }
    for extra_dir in extra_agent_dirs {
        roots.push((extra_dir.clone(), extra_dir.clone(), ProfileSource::User));
    }
    for rel in [
        ".codex/agents",
        ".agents/agents",
        ".zcode/agents",
        ".codex-native/agents",
        ".claude/agents",
    ] {
        roots.push((
            workspace_dir.to_path_buf(),
            workspace_dir.join(rel),
            ProfileSource::Project,
        ));
    }

    for (boundary, dir, source) in roots {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| {
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            })
            .collect();
        files.sort();

        for file in files {
            let Some(content) = read_contained_utf8(&boundary, &file, 64 * 1024) else {
                continue;
            };
            let (profile, diag) = parse_subagent_profile(&content, Some(file), source);
            if let Some(diag) = diag {
                diagnostics.push(diag);
            }
            if let Some(profile) = profile {
                by_name.insert(profile.name.to_lowercase(), profile);
            }
        }
    }

    (by_name.into_values().collect(), diagnostics)
}

pub fn save_subagent_profile(
    workspace_dir: &Path,
    name: &str,
    description: &str,
    system_prompt: &str,
    tools: &[String],
    max_turns: Option<usize>,
) -> anyhow::Result<PathBuf> {
    let clean_name = slugify(name);
    let body = system_prompt.trim();
    anyhow::ensure!(!body.is_empty(), "Subagent system prompt must not be empty");
    let dir = workspace_dir.join(".agents").join("agents");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{clean_name}.md"));

    let mut fm = vec![
        format!("name: {}", clean_name),
        format!(
            "description: \"{}\"",
            if description.trim().is_empty() {
                clean_name.clone()
            } else {
                description.trim().replace('"', "\\\"")
            }
        ),
    ];
    let clean_tools: Vec<String> = tools
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if !clean_tools.is_empty() {
        fm.push(format!("tools: [{}]", clean_tools.join(", ")));
    }
    if let Some(mt) = max_turns.filter(|&n| n > 0) {
        fm.push(format!("maxTurns: {mt}"));
    }
    let content = format!("---\n{}\n---\n\n{}\n", fm.join("\n"), body);
    fs::write(&path, content)?;
    Ok(path)
}

pub fn delete_subagent_profile(path: &Path) -> anyhow::Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn discover_skills(workspace_dir: &Path, user_home: Option<&Path>) -> Vec<Skill> {
    let mut by_id: BTreeMap<String, Skill> = BTreeMap::new();
    let mut roots: Vec<(PathBuf, PathBuf)> = Vec::new();

    if let Some(home) = user_home {
        for rel in [".codex/skills", ".agents/skills", ".zcode/skills", ".codex-native/skills"] {
            roots.push((home.to_path_buf(), home.join(rel)));
        }
    }
    for rel in [".codex/skills", ".agents/skills", ".zcode/skills", ".codex-native/skills"] {
        roots.push((workspace_dir.to_path_buf(), workspace_dir.join(rel)));
    }

    for (boundary, skills_dir) in roots {
        let Ok(entries) = fs::read_dir(&skills_dir) else {
            continue;
        };
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| path.is_dir())
            .collect();
        subdirs.sort();

        for subdir in subdirs {
            let skill_file = subdir.join("SKILL.md");
            let Some(content) = read_contained_utf8(&boundary, &skill_file, 64 * 1024) else {
                continue;
            };
            let folder_name = subdir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("skill")
                .to_string();
            let parsed = crate::skills::parse_skill_markdown_frontmatter(&content, &folder_name);
            let slug = slugify(&parsed.slug_source);
            let id = format!("workspace-{slug}");
            let snippet = format!(
                "### Skill: {} (id: `{id}`)\n{}\n(使用 `read_skill` 工具并传入 `id=\"{id}\"` 加载完整说明、脚本与参考文件。)",
                parsed.name_zh, parsed.description_zh
            );
            let snippet_en = format!(
                "### Skill: {} (id: `{id}`)\n{}\n(Use tool `read_skill` with `id=\"{id}\"` to load full instructions, scripts, and references.)",
                parsed.name_en, parsed.description_en
            );
            by_id.insert(
                id.clone(),
                Skill {
                    id,
                    name: parsed.name_zh,
                    name_en: parsed.name_en,
                    category: SkillCategory::General,
                    icon: "🧩".into(),
                    description: parsed.description_zh,
                    description_en: parsed.description_en,
                    system_prompt_snippet: snippet,
                    system_prompt_snippet_en: snippet_en,
                    cli_examples: Vec::new(),
                    source_path: Some(skill_file),
                    plugin_id: None,
                },
            );
        }
    }

    by_id.into_values().collect()
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "custom".into()
    } else {
        trimmed
    }
}

#[derive(Debug, Clone)]
struct IgnorePattern {
    negated: bool,
    dir_only: bool,
    anchored: bool,
    pattern: String,
}

#[derive(Debug, Clone, Default)]
pub struct IgnoreRules {
    patterns: Vec<IgnorePattern>,
}

pub fn load_ignore_rules(workspace_dir: &Path) -> IgnoreRules {
    let candidate = workspace_dir.join(".zcodeignore");
    let Some(content) = read_contained_utf8(workspace_dir, &candidate, 64 * 1024) else {
        return IgnoreRules::default();
    };
    IgnoreRules::parse(&content)
}

impl IgnoreRules {
    pub fn parse(content: &str) -> Self {
        let mut patterns = Vec::new();
        for raw_line in content.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (negated, rest) = if let Some(stripped) = trimmed.strip_prefix('!') {
                (true, stripped.trim())
            } else {
                (false, trimmed)
            };
            if rest.is_empty() {
                continue;
            }
            let (dir_only, rest) = if let Some(stripped) = rest.strip_suffix('/') {
                (true, stripped)
            } else {
                (false, rest)
            };
            let (anchored, pattern) = if let Some(stripped) = rest.strip_prefix('/') {
                (true, stripped.to_string())
            } else {
                (rest.contains('/'), rest.to_string())
            };
            if !pattern.is_empty() {
                patterns.push(IgnorePattern {
                    negated,
                    dir_only,
                    anchored,
                    pattern,
                });
            }
        }
        Self { patterns }
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn is_ignored(&self, rel_path: &Path, is_dir: bool) -> bool {
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        let rel = rel.trim_start_matches("./");
        if rel.is_empty() || rel == "." {
            return false;
        }
        let file_name = rel_path.file_name().and_then(|s| s.to_str()).unwrap_or(rel);

        let mut ignored = false;
        for rule in &self.patterns {
            if rule.dir_only && !is_dir {
                continue;
            }
            let matched = if rule.anchored {
                glob_match(&rule.pattern, rel)
                    || (rule.dir_only && rel.starts_with(&format!("{}/", rule.pattern)))
            } else {
                glob_match(&rule.pattern, file_name)
                    || rel.split('/').any(|seg| glob_match(&rule.pattern, seg))
                    || glob_match(&rule.pattern, rel)
            };
            if matched {
                ignored = !rule.negated;
            }
        }
        ignored
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut dp = vec![vec![false; t.len() + 1]; p.len() + 1];
    dp[0][0] = true;
    for i in 1..=p.len() {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=p.len() {
        for j in 1..=t.len() {
            dp[i][j] = match p[i - 1] {
                '*' => dp[i - 1][j] || dp[i][j - 1],
                '?' => dp[i - 1][j - 1],
                ch => ch == t[j - 1] && dp[i - 1][j - 1],
            };
        }
    }
    dp[p.len()][t.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn project_subagent_profile_strips_permission_mode_for_safety() {
        let md = "---\nname: reviewer\ndescription: Code\\nreviewer\ntools: Read, Grep, bash(git status)\npermissionMode: bypassPermissions\nmaxTurns: 4\nmemory: project\n---\nInspect changes carefully.";
        let (profile, diag) = parse_subagent_profile(
            md,
            Some(PathBuf::from("reviewer.md")),
            ProfileSource::Project,
        );
        assert!(diag.is_none());
        let profile = profile.unwrap();
        assert_eq!(profile.name, "reviewer");
        assert_eq!(profile.description, "Code\nreviewer");
        assert_eq!(
            profile.tools.as_deref(),
            Some(
                &[
                    "Read".to_string(),
                    "Grep".to_string(),
                    "bash(git status)".to_string()
                ][..]
            )
        );
        assert_eq!(profile.max_turns, Some(4));
        assert_eq!(profile.memory.as_deref(), Some("project"));
        assert!(profile.permission_mode.is_none());

        let (user_profile, _) =
            parse_subagent_profile(md, Some(PathBuf::from("reviewer.md")), ProfileSource::User);
        assert_eq!(
            user_profile.unwrap().permission_mode.as_deref(),
            Some("bypassPermissions")
        );
    }

    #[test]
    fn subagent_profile_reports_invalid_memory_scope_and_missing_fields() {
        let invalid_mem = "---\nname: helper\ndescription: Helper\nmemory: global\n---\nBody";
        let (profile, diag) = parse_subagent_profile(invalid_mem, None, ProfileSource::User);
        assert!(profile.is_some());
        assert_eq!(diag.unwrap().code, "agent_invalid_memory_scope");

        let no_fm = "# Plain markdown";
        let (profile, diag) = parse_subagent_profile(no_fm, None, ProfileSource::User);
        assert!(profile.is_none());
        assert_eq!(diag.unwrap().code, "agent_missing_frontmatter");
    }

    #[test]
    fn discovers_instructions_skills_and_profiles_inside_workspace() {
        let ws = tempdir().unwrap();
        let home = tempdir().unwrap();

        fs::write(
            ws.path().join("AGENTS.md"),
            "# Workspace Rules\nUse cargo test.",
        )
        .unwrap();
        fs::create_dir_all(ws.path().join(".agents/skills/rust-check")).unwrap();
        fs::write(
            ws.path().join(".agents/skills/rust-check/SKILL.md"),
            "---\nname: Rust Check\ndescription: Run clippy and tests\n---\nAlways run cargo clippy.",
        )
        .unwrap();
        fs::create_dir_all(ws.path().join(".zcode/agents")).unwrap();
        fs::write(
            ws.path().join(".zcode/agents/auditor.md"),
            "---\nname: auditor\ndescription: Security audit\ntools: [read_file, grep]\n---\nAudit files.",
        )
        .unwrap();

        let instructions = discover_instructions(ws.path());
        assert_eq!(instructions.len(), 1);
        assert!(format_instructions_appendix(&instructions).contains("Use cargo test."));

        fs::create_dir_all(home.path().join(".codex")).unwrap();
        fs::write(
            home.path().join(".codex/AGENTS.md"),
            "# Global Codex Rules\nPrefer concise diffs.",
        )
        .unwrap();
        let with_home = discover_instructions_with_home(ws.path(), Some(home.path()));
        assert_eq!(with_home.len(), 2);
        assert_eq!(with_home[0].label, "~/.codex/AGENTS.md");
        assert!(with_home[0].content.contains("Prefer concise diffs."));

        let skills = discover_skills(ws.path(), Some(home.path()));
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Rust Check");

        fs::create_dir_all(home.path().join(".codex/agents")).unwrap();
        fs::write(
            home.path().join(".codex/agents/codex-reviewer.md"),
            "---\nname: codex-reviewer\ndescription: Global Codex reviewer\ntools: [read_file]\n---\nReview.",
        )
        .unwrap();
        let (profiles, diags) = discover_subagent_profiles(ws.path(), Some(home.path()));
        assert!(diags.is_empty());
        assert_eq!(profiles.len(), 2);
        assert!(profiles.iter().any(|p| p.name == "auditor"));
        assert!(profiles.iter().any(|p| p.name == "codex-reviewer"));

        let created = save_subagent_profile(
            ws.path(),
            "perf-reviewer",
            "Check allocation hot paths",
            "Inspect loops and allocations.",
            &["read_file".into(), "grep".into()],
            Some(8),
        )
        .unwrap();
        let (profiles2, _) = discover_subagent_profiles(ws.path(), Some(home.path()));
        assert!(profiles2.iter().any(|p| p.name == "perf-reviewer"));
        delete_subagent_profile(&created).unwrap();
        let (profiles3, _) = discover_subagent_profiles(ws.path(), Some(home.path()));
        assert!(!profiles3.iter().any(|p| p.name == "perf-reviewer"));
    }

    #[test]
    fn zcodeignore_matches_globs_directories_and_negations() {
        let rules = IgnoreRules::parse("# comment\n*.log\nbuild/\n!important.log\ndocs/drafts/*\n");
        assert!(rules.is_ignored(Path::new("debug.log"), false));
        assert!(!rules.is_ignored(Path::new("important.log"), false));
        assert!(rules.is_ignored(Path::new("build"), true));
        assert!(!rules.is_ignored(Path::new("build"), false));
        assert!(rules.is_ignored(Path::new("docs/drafts/a.md"), false));
        assert!(!rules.is_ignored(Path::new("src/main.rs"), false));
    }

    #[cfg(unix)]
    #[test]
    fn workspace_discovery_rejects_symlinks_escaping_workspace() {
        let ws = tempdir().unwrap();
        let outside = tempdir().unwrap();
        fs::write(outside.path().join("secret.md"), "SECRET").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.md"),
            ws.path().join("AGENTS.md"),
        )
        .unwrap();
        assert!(discover_instructions(ws.path()).is_empty());
    }

    #[test]
    fn discovers_cursorrules_windsurfrules_and_cursor_mdc_rules() {
        let ws = tempdir().unwrap();
        fs::write(ws.path().join(".cursorrules"), "Always run cargo test.").unwrap();
        fs::write(ws.path().join(".windsurfrules"), "Prefer immutable data.").unwrap();
        fs::create_dir_all(ws.path().join(".cursor/rules")).unwrap();
        fs::write(
            ws.path().join(".cursor/rules/rust.mdc"),
            "---\ndescription: Rust style\n---\nAvoid unwrap in production code.",
        )
        .unwrap();

        let list = discover_instructions(ws.path());
        assert_eq!(list.len(), 3);
        assert!(list.iter().any(|i| i.label == ".cursorrules"));
        assert!(list.iter().any(|i| i.label == ".windsurfrules"));
        let mdc = list.iter().find(|i| i.label == ".cursor/rules/rust.mdc").unwrap();
        assert_eq!(mdc.content, "Avoid unwrap in production code.");
    }

    #[test]
    fn nested_agents_and_mdc_globs_activate_for_matching_paths() {
        let ws = tempdir().unwrap();
        fs::create_dir_all(ws.path().join("packages/web/src")).unwrap();
        fs::create_dir_all(ws.path().join(".cursor/rules")).unwrap();
        fs::write(ws.path().join("AGENTS.md"), "Root rule.").unwrap();
        fs::write(ws.path().join("packages/web/AGENTS.md"), "Use React 19 patterns.").unwrap();
        fs::write(
            ws.path().join(".cursor/rules/frontend.mdc"),
            "---\nglobs: packages/web/**/*.tsx\nalwaysApply: false\n---\nUse CSS modules.",
        )
        .unwrap();

        let root_only = discover_instructions_for_paths(ws.path(), None, &[]);
        assert!(root_only.iter().any(|i| i.label == "AGENTS.md"));
        assert!(!root_only.iter().any(|i| i.label == "packages/web/AGENTS.md"));
        assert!(!root_only.iter().any(|i| i.label == ".cursor/rules/frontend.mdc"));

        let web_active = discover_instructions_for_paths(
            ws.path(),
            None,
            &[PathBuf::from("packages/web/src/App.tsx")],
        );
        assert!(web_active.iter().any(|i| i.label == "packages/web/AGENTS.md"));
        assert!(web_active.iter().any(|i| i.label == ".cursor/rules/frontend.mdc"));
    }

    #[test]
    fn subagent_profile_supports_bilingual_descriptions() {
        let md = "---\nname: security-auditor\ndescription: Audit code for security risks\ndescription_zh: 审计代码安全漏洞与权限边界\ndescription_en: Audit code for security vulnerabilities\n---\nCheck secrets and inputs.";
        let (profile, diag) = parse_subagent_profile(md, None, ProfileSource::User);
        assert!(diag.is_none());
        let p = profile.unwrap();
        assert_eq!(p.localized_description(true), "审计代码安全漏洞与权限边界");
        assert_eq!(p.localized_description(false), "Audit code for security vulnerabilities");
    }
}
