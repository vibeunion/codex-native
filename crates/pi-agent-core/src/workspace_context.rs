use crate::skills::{Skill, SkillCategory};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_INSTRUCTION_FILE_BYTES: usize = 16 * 1024;
const MAX_INSTRUCTION_TOTAL_BYTES: usize = 32 * 1024;
const INSTRUCTION_CANDIDATES: &[&str] = &["AGENTS.md", "CLAUDE.md", ".zcode/AGENTS.md"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceInstruction {
    pub path: PathBuf,
    pub label: String,
    pub content: String,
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
    let mut instructions = Vec::new();
    let mut total_bytes = 0usize;

    for rel in INSTRUCTION_CANDIDATES {
        if total_bytes >= MAX_INSTRUCTION_TOTAL_BYTES {
            break;
        }
        let candidate = workspace_dir.join(rel);
        let remaining = MAX_INSTRUCTION_TOTAL_BYTES - total_bytes;
        let cap = MAX_INSTRUCTION_FILE_BYTES.min(remaining);
        if let Some(content) = read_contained_utf8(workspace_dir, &candidate, cap) {
            total_bytes += content.len();
            instructions.push(WorkspaceInstruction {
                path: candidate,
                label: (*rel).to_string(),
                content,
            });
        }
    }

    instructions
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
    let Some(description_raw) = scalar_field(&map, "description") else {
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
    let mut by_name: BTreeMap<String, SubagentProfile> = BTreeMap::new();
    let mut diagnostics = Vec::new();

    let mut roots: Vec<(PathBuf, PathBuf, ProfileSource)> = Vec::new();
    if let Some(home) = user_home {
        for rel in [".agents/agents", ".zcode/agents"] {
            roots.push((home.to_path_buf(), home.join(rel), ProfileSource::User));
        }
    }
    for rel in [".agents/agents", ".zcode/agents", ".claude/agents"] {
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

pub fn discover_skills(workspace_dir: &Path, user_home: Option<&Path>) -> Vec<Skill> {
    let mut by_id: BTreeMap<String, Skill> = BTreeMap::new();
    let mut roots: Vec<(PathBuf, PathBuf)> = Vec::new();

    if let Some(home) = user_home {
        for rel in [".agents/skills", ".zcode/skills"] {
            roots.push((home.to_path_buf(), home.join(rel)));
        }
    }
    for rel in [".agents/skills", ".zcode/skills"] {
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
            let (fm_name, fm_desc, body) = match split_frontmatter(&content) {
                Some((fm, body)) => {
                    let map = parse_frontmatter_map(&fm);
                    (
                        scalar_field(&map, "name"),
                        scalar_field(&map, "description"),
                        body,
                    )
                }
                None => (None, None, content),
            };
            let name = fm_name.unwrap_or_else(|| folder_name.clone());
            let description = fm_desc.unwrap_or_else(|| {
                body.lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty() && !line.starts_with('#'))
                    .unwrap_or("Workspace skill")
                    .chars()
                    .take(160)
                    .collect()
            });
            let slug = slugify(&name);
            let id = format!("workspace-{slug}");
            let snippet = format!(
                "### Skill: {name}\n{}\n{}",
                description,
                body.trim().lines().take(24).collect::<Vec<_>>().join("\n")
            );
            by_id.insert(
                id.clone(),
                Skill {
                    id,
                    name: name.clone(),
                    name_en: name,
                    category: SkillCategory::General,
                    icon: "🧩".into(),
                    description: description.clone(),
                    description_en: description,
                    system_prompt_snippet: snippet,
                    cli_examples: Vec::new(),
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

        let skills = discover_skills(ws.path(), Some(home.path()));
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Rust Check");

        let (profiles, diags) = discover_subagent_profiles(ws.path(), Some(home.path()));
        assert!(diags.is_empty());
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "auditor");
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
}
