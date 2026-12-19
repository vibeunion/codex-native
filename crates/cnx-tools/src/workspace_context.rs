pub use crate::skills::discovery::discover_skills;
pub use cnx_protocol::paths::user_home_dir;
use cnx_protocol::paths::{canonicalize_clean, join_relative_components, read_contained_utf8};
use cnx_protocol::util::slugify;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_INSTRUCTION_FILE_BYTES: usize = 16 * 1024;
const MAX_INSTRUCTION_TOTAL_BYTES: usize = 48 * 1024;
/// Hard 5-minute safeguard for loading project instructions across slow/network mounts (`#66604`).
pub const PROJECT_INSTRUCTIONS_LOAD_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(300);
const MAX_CURSOR_RULE_FILES: usize = 256;
const INSTRUCTION_CANDIDATES: &[&str] = &[
    "AGENTS.md",
    "AGENTS.override.md",
    "CLAUDE.md",
    ".cnx/AGENTS.md",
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
    #[serde(default)]
    pub knowledge_tokens: usize,
    pub ide_tokens: usize,
    pub tools_tokens: usize,
    #[serde(default)]
    pub mcp_tokens: usize,
    pub history_tokens: usize,
    pub total_tokens: usize,
}

pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let chars = text.chars().count();
    chars.div_ceil(4)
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
    #[serde(default)]
    pub model: Option<String>,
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

pub fn discover_instructions(workspace_dir: &Path) -> Vec<WorkspaceInstruction> {
    discover_instructions_with_home(workspace_dir, None)
}

pub fn discover_instructions_with_home(
    workspace_dir: &Path,
    user_home: Option<&Path>,
) -> Vec<WorkspaceInstruction> {
    discover_instructions_for_paths(workspace_dir, user_home, &[])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathGlobTok {
    DoubleStar,
    Star,
    AnyNonSlash,
    Lit(char),
}

pub fn matches_glob_pattern(pattern: &str, rel_path: &str) -> bool {
    let trimmed_pat = pattern.trim();
    let pat_cow: std::borrow::Cow<'_, str> = if trimmed_pat.contains('\\') {
        std::borrow::Cow::Owned(trimmed_pat.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(trimmed_pat)
    };
    let pat_clean = pat_cow.trim_start_matches("./");
    if pat_clean.is_empty() {
        return false;
    }
    if pat_clean == "*" || pat_clean == "**" || pat_clean == "**/*" {
        return true;
    }
    let trimmed_rel = rel_path.trim();
    let norm_cow: std::borrow::Cow<'_, str> = if trimmed_rel.contains('\\') {
        std::borrow::Cow::Owned(trimmed_rel.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(trimmed_rel)
    };
    let norm_path = norm_cow.trim_start_matches("./");

    let mut tokens = Vec::with_capacity(pat_clean.len());
    let mut pat_rest = pat_clean;
    while !pat_rest.is_empty() {
        if let Some(after) = pat_rest.strip_prefix("**") {
            tokens.push(PathGlobTok::DoubleStar);
            pat_rest = after.strip_prefix('/').unwrap_or(after);
        } else if let Some(after) = pat_rest.strip_prefix('*') {
            tokens.push(PathGlobTok::Star);
            pat_rest = after;
        } else if let Some(after) = pat_rest.strip_prefix('?') {
            tokens.push(PathGlobTok::AnyNonSlash);
            pat_rest = after;
        } else if let Some(ch) = pat_rest.chars().next() {
            tokens.push(PathGlobTok::Lit(ch));
            pat_rest = &pat_rest[ch.len_utf8()..];
        }
    }

    let text_chars: Vec<char> = norm_path.chars().collect();
    let n = text_chars.len();
    let mut prev = vec![false; n + 1];
    let mut curr = vec![false; n + 1];
    prev[0] = true;

    for tok in tokens {
        match tok {
            PathGlobTok::DoubleStar => {
                curr[0] = prev[0];
                for j in 1..=n {
                    curr[j] = prev[j] || curr[j - 1];
                }
            }
            PathGlobTok::Star => {
                curr[0] = prev[0];
                for j in 1..=n {
                    curr[j] = prev[j] || (text_chars[j - 1] != '/' && curr[j - 1]);
                }
            }
            PathGlobTok::AnyNonSlash => {
                curr[0] = false;
                for j in 1..=n {
                    curr[j] = prev[j - 1] && text_chars[j - 1] != '/';
                }
            }
            PathGlobTok::Lit(c) => {
                curr[0] = false;
                for j in 1..=n {
                    curr[j] = prev[j - 1] && text_chars[j - 1] == c;
                }
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[n]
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
        Some(FrontmatterValue::Scalar(s)) => {
            !matches!(s.trim().to_ascii_lowercase().as_str(), "false" | "0" | "no")
        }
        _ => globs.is_empty(),
    };
    (globs, always_apply, body.trim().to_string())
}

fn read_contained_utf8_with_canon(
    canonical_root: &Path,
    candidate: &Path,
    max_bytes: usize,
) -> Option<(PathBuf, String)> {
    use std::io::Read;
    let canonical_target = canonicalize_clean(candidate).ok()?;
    if !canonical_target.starts_with(canonical_root) {
        return None;
    }
    let metadata = fs::metadata(&canonical_target).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let file = fs::File::open(&canonical_target).ok()?;
    let read_cap = max_bytes.saturating_add(4096) as u64;
    let mut buf = Vec::new();
    file.take(read_cap).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() <= max_bytes {
        return Some((canonical_target, trimmed.to_string()));
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    Some((
        canonical_target,
        format!("{}\n… [truncated]", trimmed[..end].trim_end()),
    ))
}

pub fn discover_instructions_for_paths(
    workspace_dir: &Path,
    user_home: Option<&Path>,
    active_paths: &[PathBuf],
) -> Vec<WorkspaceInstruction> {
    discover_instructions_for_paths_with_timeout(
        workspace_dir,
        user_home,
        active_paths,
        PROJECT_INSTRUCTIONS_LOAD_TIMEOUT,
    )
}

pub fn discover_instructions_for_paths_with_timeout(
    workspace_dir: &Path,
    user_home: Option<&Path>,
    active_paths: &[PathBuf],
    timeout: std::time::Duration,
) -> Vec<WorkspaceInstruction> {
    let deadline = std::time::Instant::now() + timeout;
    let mut instructions = Vec::new();
    let mut seen_canon = std::collections::HashSet::new();
    let mut total_bytes = 0usize;

    if let Some(home) = user_home {
        let codex_dir = home.join(".codex");
        if let Ok(codex_canon) = canonicalize_clean(&codex_dir) {
            for file_name in ["AGENTS.md", "AGENTS.override.md"] {
                if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES
                    || std::time::Instant::now() >= deadline
                {
                    break;
                }
                let candidate = codex_dir.join(file_name);
                let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
                let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
                if let Some((canon, content)) =
                    read_contained_utf8_with_canon(&codex_canon, &candidate, cap)
                {
                    seen_canon.insert(canon);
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
    }

    let ws_canon =
        canonicalize_clean(workspace_dir).unwrap_or_else(|_| workspace_dir.to_path_buf());
    for rel in INSTRUCTION_CANDIDATES {
        if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES || std::time::Instant::now() >= deadline {
            break;
        }
        let candidate = join_relative_components(workspace_dir, Path::new(rel));
        let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
        let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
        if let Some((canon, content)) = read_contained_utf8_with_canon(&ws_canon, &candidate, cap) {
            if !seen_canon.insert(canon) {
                continue;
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
    let canonicalize_within_workspace = |raw_path: &Path| -> PathBuf {
        if !raw_path.is_absolute() {
            let joined = join_relative_components(&ws_canon, raw_path);
            return canonicalize_clean(&joined).unwrap_or(joined);
        }
        if let Ok(canon) = canonicalize_clean(raw_path) {
            return canon;
        }
        if let Ok(rel) = raw_path.strip_prefix(workspace_dir) {
            return join_relative_components(&ws_canon, rel);
        }
        let mut cursor = raw_path;
        while let Some(parent) = cursor.parent() {
            if let Ok(canon_parent) = canonicalize_clean(parent) {
                if let Ok(tail) = raw_path.strip_prefix(parent) {
                    return join_relative_components(&canon_parent, tail);
                }
                break;
            }
            cursor = parent;
        }
        cnx_protocol::paths::strip_windows_verbatim_path(raw_path.to_path_buf())
    };

    let mut rel_active_strings: Vec<String> = Vec::new();
    let mut seen_nested_dirs = std::collections::HashSet::new();
    let mut nested_dirs: Vec<PathBuf> = Vec::new();
    for raw_path in active_paths {
        let abs = canonicalize_within_workspace(raw_path);
        if let Ok(rel) = abs.strip_prefix(&ws_canon) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !rel_str.is_empty() {
                rel_active_strings.push(rel_str);
            }
            let dir_target = if abs.is_dir() {
                abs.clone()
            } else {
                abs.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| ws_canon.clone())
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
                if seen_nested_dirs.insert(d.clone()) {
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
            if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES || std::time::Instant::now() >= deadline {
                break;
            }
            let candidate = dir.join(fname);
            let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
            let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
            if let Some((canon, content)) =
                read_contained_utf8_with_canon(&ws_canon, &candidate, cap)
            {
                if !seen_canon.insert(canon) {
                    continue;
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
                .take(MAX_CURSOR_RULE_FILES * 2)
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    matches!(
                        p.extension().and_then(|e| e.to_str()),
                        Some("mdc") | Some("md")
                    )
                })
                .take(MAX_CURSOR_RULE_FILES)
                .collect();
            rule_paths.sort();
            for candidate in rule_paths {
                if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES
                    || std::time::Instant::now() >= deadline
                {
                    break;
                }
                let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
                let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
                if let Some((_canon, raw_content)) =
                    read_contained_utf8_with_canon(&ws_canon, &candidate, cap)
                {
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

#[allow(clippy::too_many_arguments)]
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
    build_prompt_context_breakdown_full(
        system_base_tokens,
        instructions,
        disabled_labels,
        skills_tokens,
        memories_tokens,
        0,
        ide_tokens,
        tools_tokens,
        0,
        history_tokens,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_prompt_context_breakdown_full(
    system_base_tokens: usize,
    instructions: &[WorkspaceInstruction],
    disabled_labels: &std::collections::HashSet<String>,
    skills_tokens: usize,
    memories_tokens: usize,
    knowledge_tokens: usize,
    ide_tokens: usize,
    tools_tokens: usize,
    mcp_tokens: usize,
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
        .saturating_add(knowledge_tokens)
        .saturating_add(ide_tokens)
        .saturating_add(tools_tokens)
        .saturating_add(mcp_tokens)
        .saturating_add(history_tokens);
    PromptContextBreakdown {
        system_tokens: system_base_tokens,
        instruction_items,
        skills_tokens,
        memories_tokens,
        knowledge_tokens,
        ide_tokens,
        tools_tokens,
        mcp_tokens,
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

pub fn default_agents_md_template(is_override: bool) -> &'static str {
    if is_override {
        "# AGENTS.override.md (Local Personal Overrides — keep untracked or personal)\n\n## Preferences\n- Keep responses concise.\n- Always explain risky shell commands before running.\n"
    } else {
        "# AGENTS.md (Repository Agent Guidelines)\n\n## Project Conventions\n- Build & verify with repo test suite before finishing.\n- Preserve public API compatibility and existing docstrings.\n\n## Directories\n- `src/`: Core source code\n- `tests/`: Automated tests\n"
    }
}

pub fn read_workspace_instruction_file(
    workspace: &Path,
    is_override: bool,
) -> (PathBuf, Option<String>) {
    let fname = if is_override {
        "AGENTS.override.md"
    } else {
        "AGENTS.md"
    };
    let path = workspace.join(fname);
    let content = read_contained_utf8(workspace, &path, 256 * 1024);
    (path, content)
}

fn ensure_contained_non_symlink_parent(boundary: &Path, dir: &Path) -> anyhow::Result<PathBuf> {
    let canon_boundary = canonicalize_clean(boundary)?;
    fs::create_dir_all(dir)?;
    if fs::symlink_metadata(dir)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        anyhow::bail!("Target directory must not be a symlink");
    }
    let canon_dir = canonicalize_clean(dir)?;
    anyhow::ensure!(
        canon_dir.starts_with(&canon_boundary),
        "Target directory escapes workspace boundary"
    );
    Ok(canon_dir)
}

fn write_contained_utf8_atomic(
    boundary: &Path,
    path: &Path,
    content: &str,
) -> anyhow::Result<PathBuf> {
    use std::io::Write as _;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Target file path has no parent directory"))?;
    let canon_parent = ensure_contained_non_symlink_parent(boundary, parent)?;
    let file_name = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("Target file path has no filename"))?;
    let target = canon_parent.join(file_name);
    if let Ok(meta) = fs::symlink_metadata(&target) {
        anyhow::ensure!(
            !meta.file_type().is_symlink(),
            "Refusing to overwrite symlink target"
        );
    }
    let nonce: u64 = rand::random();
    let stage = canon_parent.join(format!(".tmp-write-{}-{nonce:016x}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stage)?;
    let write_res = (|| -> anyhow::Result<()> {
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&stage);
        return Err(err);
    }
    if let Err(err) = fs::rename(&stage, &target) {
        let _ = fs::remove_file(&stage);
        return Err(err.into());
    }
    Ok(target)
}

pub fn save_workspace_instruction_file(
    workspace: &Path,
    is_override: bool,
    content: &str,
) -> anyhow::Result<PathBuf> {
    let fname = if is_override {
        "AGENTS.override.md"
    } else {
        "AGENTS.md"
    };
    let path = workspace.join(fname);
    let _ = write_contained_utf8_atomic(workspace, &path, content)?;
    Ok(path)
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

    let model = scalar_field(&map, "model").filter(|m| !m.trim().is_empty());
    let profile = SubagentProfile {
        name,
        description,
        description_zh,
        description_en,
        source,
        system_prompt: body.trim().to_string(),
        path,
        model,
        tools,
        disallowed_tools,
        skills,
        max_turns,
        permission_mode,
        memory,
    };
    (Some(profile), diagnostic)
}

fn parse_toml_kv_map(content: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let lines: Vec<&str> = content.lines().collect();
    let mut idx = 0usize;
    while idx < lines.len() {
        let raw_line = lines[idx].trim();
        idx += 1;
        if raw_line.is_empty() || raw_line.starts_with('#') || raw_line.starts_with('[') {
            continue;
        }
        let Some((k_raw, v_raw)) = raw_line.split_once('=') else {
            continue;
        };
        let key = k_raw
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_string();
        if key.is_empty() {
            continue;
        }
        let v_trimmed = v_raw.trim();
        if let Some(quote) = ["\"\"\"", "'''"]
            .into_iter()
            .find(|q| v_trimmed.starts_with(*q))
        {
            let after_open = &v_trimmed[quote.len()..];
            if let Some(end_pos) = after_open.find(quote) {
                map.insert(key, after_open[..end_pos].to_string());
                continue;
            }
            let mut buf = String::new();
            if !after_open.is_empty() {
                buf.push_str(after_open);
                buf.push('\n');
            }
            while idx < lines.len() {
                let next_line = lines[idx];
                idx += 1;
                if let Some(end_pos) = next_line.find(quote) {
                    buf.push_str(&next_line[..end_pos]);
                    break;
                }
                buf.push_str(next_line);
                buf.push('\n');
            }
            map.insert(key, buf.trim_end_matches('\n').to_string());
            continue;
        }
        if v_trimmed.starts_with('[') && !v_trimmed.contains(']') {
            let mut arr_buf = v_trimmed.to_string();
            while idx < lines.len() {
                let next_line = lines[idx].trim();
                idx += 1;
                if !next_line.starts_with('#') {
                    arr_buf.push(' ');
                    arr_buf.push_str(next_line);
                }
                if next_line.contains(']') {
                    break;
                }
            }
            map.insert(key, arr_buf);
            continue;
        }
        let cleaned = if (v_trimmed.starts_with('"')
            && v_trimmed.ends_with('"')
            && v_trimmed.len() >= 2)
            || (v_trimmed.starts_with('\'') && v_trimmed.ends_with('\'') && v_trimmed.len() >= 2)
        {
            v_trimmed[1..v_trimmed.len() - 1]
                .replace("\\n", "\n")
                .replace("\\\"", "\"")
        } else {
            v_trimmed
                .split('#')
                .next()
                .unwrap_or(v_trimmed)
                .trim()
                .to_string()
        };
        map.insert(key, cleaned);
    }
    map
}

fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let inner = raw.trim().trim_start_matches('[').trim_end_matches(']');
    inner
        .split(',')
        .map(|item| {
            item.trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// Parses official OpenAI Codex `.codex/agents/*.toml` custom subagent definitions.
pub fn parse_subagent_toml_profile(
    content: &str,
    path: Option<PathBuf>,
    source: ProfileSource,
) -> (Option<SubagentProfile>, Option<ProfileDiagnostic>) {
    let path_label = path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<inline.toml>".into());
    let kv = parse_toml_kv_map(content);
    let stem_fallback = path
        .as_ref()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let Some(name) = kv
        .get("name")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(stem_fallback)
    else {
        return (
            None,
            Some(ProfileDiagnostic {
                code: "agent_missing_required_toml_field",
                message: format!("Agent TOML must include name: {path_label}"),
                path,
            }),
        );
    };
    let description = kv
        .get("description")
        .or_else(|| kv.get("description_en"))
        .or_else(|| kv.get("description_zh"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Codex subagent {name}"));
    let description_zh = kv
        .get("description_zh")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| description.clone());
    let description_en = kv
        .get("description_en")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| description.clone());
    let system_prompt = kv
        .get("developer_instructions")
        .or_else(|| kv.get("instructions"))
        .or_else(|| kv.get("system_prompt"))
        .or_else(|| kv.get("prompt"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let model = kv
        .get("model")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let tools = kv
        .get("tools")
        .or_else(|| kv.get("allowed_tools"))
        .map(|raw| parse_toml_string_array(raw))
        .filter(|v| !v.is_empty());
    let disallowed_tools = kv
        .get("disallowed_tools")
        .or_else(|| kv.get("disallowedTools"))
        .map(|raw| parse_toml_string_array(raw))
        .filter(|v| !v.is_empty());
    let skills = kv
        .get("skills")
        .map(|raw| parse_toml_string_array(raw))
        .filter(|v| !v.is_empty());
    let max_turns = kv
        .get("max_turns")
        .or_else(|| kv.get("maxTurns"))
        .and_then(|raw| raw.parse::<usize>().ok().filter(|n| *n > 0));
    let parsed_perm = kv
        .get("permission_mode")
        .or_else(|| kv.get("permissionMode"))
        .or_else(|| kv.get("approval_policy"))
        .map(|s| s.trim().to_string())
        .filter(|v| {
            matches!(
                v.as_str(),
                "acceptEdits" | "auto" | "bypassPermissions" | "default" | "dontAsk" | "plan"
            )
        });
    let permission_mode = match source {
        ProfileSource::Project => None,
        ProfileSource::User => parsed_perm,
    };
    let memory = kv
        .get("memory")
        .map(|s| s.trim().to_string())
        .filter(|v| matches!(v.as_str(), "user" | "project" | "local"));

    (
        Some(SubagentProfile {
            name,
            description,
            description_zh,
            description_en,
            source,
            system_prompt,
            path,
            model,
            tools,
            disallowed_tools,
            skills,
            max_turns,
            permission_mode,
            memory,
        }),
        None,
    )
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
            ".cnx/agents",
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
        ".cnx/agents",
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
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("toml")
                    })
            })
            .collect();
        files.sort();

        for file in files {
            let Some(content) = read_contained_utf8(&boundary, &file, 64 * 1024) else {
                continue;
            };
            let is_toml = file
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
            let (profile, diag) = if is_toml {
                parse_subagent_toml_profile(&content, Some(file), source)
            } else {
                parse_subagent_profile(&content, Some(file), source)
            };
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
    let _ = write_contained_utf8_atomic(workspace_dir, &path, &content)?;
    Ok(path)
}

pub fn delete_subagent_profile(path: &Path) -> anyhow::Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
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
    let candidate = workspace_dir.join(".cnxignore");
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
        if self.patterns.is_empty() {
            return false;
        }
        let raw_lossy = rel_path.to_string_lossy();
        let rel_cow: std::borrow::Cow<'_, str> = if raw_lossy.contains('\\') {
            std::borrow::Cow::Owned(raw_lossy.replace('\\', "/"))
        } else {
            raw_lossy
        };
        let rel = rel_cow.trim_start_matches("./");
        if rel.is_empty() || rel == "." {
            return false;
        }
        let mut ignored = false;
        let has_slash = rel.contains('/');
        for rule in &self.patterns {
            if (!rule.negated && ignored) || (rule.negated && !ignored) {
                continue;
            }
            let matched = if rule.dir_only {
                if rule.anchored {
                    (is_dir && glob_match(&rule.pattern, rel))
                        || rel
                            .strip_prefix(rule.pattern.as_str())
                            .is_some_and(|rest| rest.starts_with('/'))
                        || (rule.pattern.contains('*')
                            && rel
                                .rsplit_once('/')
                                .is_some_and(|(parent, _)| glob_match(&rule.pattern, parent)))
                } else if is_dir {
                    rel.split('/').any(|seg| glob_match(&rule.pattern, seg))
                        || glob_match(&rule.pattern, rel)
                } else {
                    rel.rsplit_once('/').is_some_and(|(parent, _)| {
                        parent.split('/').any(|seg| glob_match(&rule.pattern, seg))
                            || glob_match(&rule.pattern, parent)
                    })
                }
            } else if rule.anchored {
                glob_match(&rule.pattern, rel)
            } else if has_slash {
                rel.split('/').any(|seg| glob_match(&rule.pattern, seg))
                    || glob_match(&rule.pattern, rel)
            } else {
                glob_match(&rule.pattern, rel)
            };
            if matched {
                ignored = !rule.negated;
            }
        }
        ignored
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    if pattern.is_ascii() && text.is_ascii() {
        let p = pattern.as_bytes();
        let t = text.as_bytes();
        let (mut pi, mut ti) = (0usize, 0usize);
        let (mut star_pi, mut match_ti) = (None::<usize>, 0usize);
        while ti < t.len() {
            if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
                pi += 1;
                ti += 1;
            } else if pi < p.len() && p[pi] == b'*' {
                star_pi = Some(pi);
                match_ti = ti;
                pi += 1;
            } else if let Some(sp) = star_pi {
                pi = sp + 1;
                match_ti += 1;
                ti = match_ti;
            } else {
                return false;
            }
        }
        while pi < p.len() && p[pi] == b'*' {
            pi += 1;
        }
        return pi == p.len();
    }

    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut match_ti) = (None::<usize>, 0usize);
    while ti < text.len() {
        let tc = text[ti..].chars().next().unwrap();
        if let Some(pc) = pattern[pi..].chars().next() {
            if pc == '?' || pc == tc {
                pi += pc.len_utf8();
                ti += tc.len_utf8();
                continue;
            } else if pc == '*' {
                star_pi = Some(pi);
                match_ti = ti;
                pi += 1;
                continue;
            }
        }
        if let Some(sp) = star_pi {
            pi = sp + 1;
            let mc = text[match_ti..].chars().next().unwrap();
            match_ti += mc.len_utf8();
            ti = match_ti;
        } else {
            return false;
        }
    }
    pattern[pi..].bytes().all(|b| b == b'*')
}

const KNOWN_BUILTIN_SUBAGENT_TOOLS: &[&str] = &[
    "read",
    "read_file",
    "write_file",
    "edit_file",
    "apply_patch",
    "grep",
    "glob",
    "find",
    "find_files",
    "bash",
    "exec_command",
    "lsp_definition",
    "lsp_references",
    "lsp_hover",
    "lsp_diagnostics",
    "kb_list_sources",
    "kb_search",
    "kb_read_section",
    "doc_inspect_pages",
    "kb_flywheel",
    "office",
    "calc",
    "todo",
    "web_search",
    "fetch_url",
    "browser",
    "desktop",
    "tool_search",
    "mcp_search_tools",
    "mcp_read_resource",
    "mcp_get_prompt",
];

/// Validates a custom sub-agent profile name and tool allowlist inline before persistence or delegation.
pub fn validate_subagent_profile_inline(raw_name: &str, allowed_tools: &[String]) -> Vec<String> {
    let mut errors = Vec::new();
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        errors.push("Profile name cannot be empty".into());
    } else {
        if trimmed.len() > 48 {
            errors.push("Profile name must be 48 characters or fewer".into());
        }
        if !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            errors.push(
                "Profile name may only contain ASCII letters, digits, hyphens (-), and underscores (_)"
                    .into(),
            );
        }
        if matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "default" | "system" | "root" | "parent" | "delegate_agents"
        ) {
            errors.push(format!("Profile name '{trimmed}' is reserved"));
        }
    }
    for raw_tool in allowed_tools {
        let t = raw_tool.trim().to_ascii_lowercase();
        if t.is_empty() || t == "*" || t.starts_with("mcp__") || t.starts_with("mcp_") {
            continue;
        }
        if !KNOWN_BUILTIN_SUBAGENT_TOOLS.contains(&t.as_str()) {
            errors.push(format!(
                "Unknown built-in tool '{raw_tool}' in profile allowlist"
            ));
        }
    }
    errors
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
        fs::create_dir_all(ws.path().join(".cnx/agents")).unwrap();
        fs::write(
            ws.path().join(".cnx/agents/auditor.md"),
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
    fn cnxignore_matches_globs_directories_and_negations() {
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
        let mdc = list
            .iter()
            .find(|i| i.label == ".cursor/rules/rust.mdc")
            .unwrap();
        assert_eq!(mdc.content, "Avoid unwrap in production code.");
    }

    #[test]
    fn nested_agents_and_mdc_globs_activate_for_matching_paths() {
        let ws = tempdir().unwrap();
        fs::create_dir_all(ws.path().join("packages/web/src")).unwrap();
        fs::create_dir_all(ws.path().join(".cursor/rules")).unwrap();
        fs::write(ws.path().join("AGENTS.md"), "Root rule.").unwrap();
        fs::write(
            ws.path().join("packages/web/AGENTS.md"),
            "Use React 19 patterns.",
        )
        .unwrap();
        fs::write(
            ws.path().join(".cursor/rules/frontend.mdc"),
            "---\nglobs: packages/web/**/*.tsx\nalwaysApply: false\n---\nUse CSS modules.",
        )
        .unwrap();

        let root_only = discover_instructions_for_paths(ws.path(), None, &[]);
        assert!(root_only.iter().any(|i| i.label == "AGENTS.md"));
        assert!(!root_only
            .iter()
            .any(|i| i.label == "packages/web/AGENTS.md"));
        assert!(!root_only
            .iter()
            .any(|i| i.label == ".cursor/rules/frontend.mdc"));

        let web_active = discover_instructions_for_paths(
            ws.path(),
            None,
            &[PathBuf::from("packages/web/src/App.tsx")],
        );
        assert!(web_active
            .iter()
            .any(|i| i.label == "packages/web/AGENTS.md"));
        assert!(web_active
            .iter()
            .any(|i| i.label == ".cursor/rules/frontend.mdc"));

        #[cfg(unix)]
        {
            let link_parent = tempdir().unwrap();
            let symlink_ws = link_parent.path().join("ws_link");
            std::os::unix::fs::symlink(ws.path(), &symlink_ws).unwrap();
            let unsaved_draft_via_symlink = symlink_ws.join("packages/web/src/DraftUnsaved.tsx");
            let via_symlink =
                discover_instructions_for_paths(&symlink_ws, None, &[unsaved_draft_via_symlink]);
            assert!(via_symlink
                .iter()
                .any(|i| i.label == "packages/web/AGENTS.md"));
            assert!(via_symlink
                .iter()
                .any(|i| i.label == ".cursor/rules/frontend.mdc"));
        }
    }

    #[test]
    fn subagent_profile_supports_bilingual_descriptions() {
        let md = "---\nname: security-auditor\ndescription: Audit code for security risks\ndescription_zh: 审计代码安全漏洞与权限边界\ndescription_en: Audit code for security vulnerabilities\n---\nCheck secrets and inputs.";
        let (profile, diag) = parse_subagent_profile(md, None, ProfileSource::User);
        assert!(diag.is_none());
        let p = profile.unwrap();
        assert_eq!(p.localized_description(true), "审计代码安全漏洞与权限边界");
        assert_eq!(
            p.localized_description(false),
            "Audit code for security vulnerabilities"
        );

        let dir = tempdir().unwrap();
        let (_, missing) = read_workspace_instruction_file(dir.path(), false);
        assert!(missing.is_none());
        let saved =
            save_workspace_instruction_file(dir.path(), true, default_agents_md_template(true))
                .unwrap();
        assert!(saved.ends_with("AGENTS.override.md"));
        let (_, loaded) = read_workspace_instruction_file(dir.path(), true);
        assert!(loaded.unwrap().contains("AGENTS.override.md"));
    }

    #[test]
    fn glob_and_ignore_rules_handle_anchored_unicode_and_multi_star_linearly() {
        assert!(!IgnoreRules::default().is_ignored(Path::new("src/main.rs"), false));
        let rules = IgnoreRules::parse("/build/\ndist/*.js\n!dist/keep.js\n*.tmp\n文档/*.bak\n");
        assert!(rules.is_ignored(Path::new("build"), true));
        assert!(rules.is_ignored(Path::new("build/sub"), true));
        assert!(rules.is_ignored(Path::new("dist/bundle.js"), false));
        assert!(!rules.is_ignored(Path::new("dist/keep.js"), false));
        assert!(rules.is_ignored(Path::new("foo/cache.tmp"), false));
        assert!(rules.is_ignored(Path::new("文档/草稿.bak"), false));

        assert!(glob_match("*测试?", "你好测试1"));
        assert!(!glob_match("*.rs", "main.ts"));

        assert!(matches_glob_pattern(
            "packages/web/**/*.tsx",
            "packages/web/App.tsx"
        ));
        assert!(!matches_glob_pattern(
            "packages/web/*.tsx",
            "packages/web/sub/App.tsx"
        ));
        assert!(!matches_glob_pattern(
            "**/*a*a*a*a*a*a*a*a*a*b",
            &"a".repeat(40)
        ));

        let dir_only = IgnoreRules::parse("target/\n/build/\n");
        assert!(dir_only.is_ignored(Path::new("target/app.rs"), false));
        assert!(dir_only.is_ignored(Path::new("build/sub/x.o"), false));
        assert!(!dir_only.is_ignored(Path::new("target"), false));
        assert!(dir_only.is_ignored(Path::new("target"), true));
    }

    #[test]
    fn discovers_official_codex_agents_toml_profiles_with_multiline_instructions() {
        let ws = tempfile::tempdir().unwrap();
        let agents_dir = ws.path().join(".codex/agents");
        fs::create_dir_all(&agents_dir).unwrap();
        fs::write(
            agents_dir.join("sec-auditor.toml"),
            r#"
description = "Security auditor for auth and sandbox changes"
model = "gpt-6.3-astra"
max_turns = 8
tools = ["read_file", "grep", "find"]
permission_mode = "bypassPermissions"
developer_instructions = """
Audit all auth, hook, and sandbox boundaries carefully.
Report file:line evidence.
"""
"#,
        )
        .unwrap();

        let (profiles, diags) = discover_subagent_profiles(ws.path(), None);
        assert!(diags.is_empty());
        let sec = profiles.iter().find(|p| p.name == "sec-auditor").unwrap();
        assert_eq!(sec.model.as_deref(), Some("gpt-6.3-astra"));
        assert_eq!(sec.max_turns, Some(8));
        assert_eq!(
            sec.tools.as_deref(),
            Some(
                &[
                    "read_file".to_string(),
                    "grep".to_string(),
                    "find".to_string()
                ][..]
            )
        );
        // Project TOML profile must not escalate permission_mode
        assert!(sec.permission_mode.is_none());
        assert!(sec
            .system_prompt
            .contains("Audit all auth, hook, and sandbox boundaries"));
    }
}
