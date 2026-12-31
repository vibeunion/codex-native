#[path = "custom_prompts/cua_templates.rs"]
pub mod cua_templates;

pub use cua_templates::{
    builtin_cua_prompt_templates, format_cua_templates_catalog_markdown,
    install_builtin_cua_prompts, resolve_cua_subcommand_slug, CUA_COMPUTER_USE_SKILL_ID,
};

use anyhow::Result;
use cnx_tools::workspace_context::ProfileSource;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomPromptTemplate {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub description_zh: String,
    #[serde(default)]
    pub description_en: String,
    pub body: String,
    pub source: ProfileSource,
    pub path: PathBuf,
}

impl CustomPromptTemplate {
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

    pub fn is_builtin(&self) -> bool {
        self.path.as_os_str().is_empty()
    }

    pub fn requires_cua_skill(&self) -> bool {
        self.name.starts_with("cua-") || self.body.contains("get_window_state")
    }
}

pub fn codex_user_prompts_dir(home_dir: Option<&Path>) -> Option<PathBuf> {
    home_dir.map(|h| h.join(".codex").join("prompts"))
}

pub fn default_user_prompts_dir(home_dir: Option<&Path>) -> Option<PathBuf> {
    home_dir.map(|h| h.join(".codex-native").join("prompts"))
}

pub fn project_prompts_dir(workspace_dir: &Path) -> PathBuf {
    workspace_dir.join(".codex").join("prompts")
}

pub fn sanitize_prompt_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().trim_start_matches('/').chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let clean = out.trim_matches('-').to_string();
    if clean.is_empty() {
        "custom-prompt".into()
    } else {
        clean.chars().take(48).collect()
    }
}

fn parse_prompt_markdown(raw: &str, fallback_name: &str) -> (String, String, String, String) {
    let normalized = raw.replace("\r\n", "\n");
    if let Some(after_start) = normalized.strip_prefix("---\n") {
        if let Some(end_idx) = after_start.find("\n---\n") {
            let fm = &after_start[..end_idx];
            let body = after_start[end_idx + 5..].trim().to_string();
            let mut desc = None;
            let mut desc_zh = None;
            let mut desc_en = None;
            for line in fm.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                    if val.is_empty() {
                        continue;
                    }
                    if k.trim().eq_ignore_ascii_case("description") {
                        desc = Some(val);
                    } else if k.trim().eq_ignore_ascii_case("description_zh") {
                        desc_zh = Some(val);
                    } else if k.trim().eq_ignore_ascii_case("description_en") {
                        desc_en = Some(val);
                    }
                }
            }
            let fallback_desc = || {
                body.lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or(fallback_name)
                    .chars()
                    .take(120)
                    .collect::<String>()
            };
            let description = desc
                .clone()
                .or_else(|| desc_zh.clone())
                .or_else(|| desc_en.clone())
                .unwrap_or_else(fallback_desc);
            let description_zh = desc_zh.unwrap_or_else(|| description.clone());
            let description_en = desc_en.unwrap_or_else(|| description.clone());
            return (description, description_zh, description_en, body);
        }
    }
    let body = normalized.trim().to_string();
    let description: String = body
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(fallback_name)
        .trim_start_matches('#')
        .trim()
        .chars()
        .take(120)
        .collect();
    (description.clone(), description.clone(), description, body)
}

pub fn discover_custom_prompts(
    workspace_dir: &Path,
    home_dir: Option<&Path>,
) -> Vec<CustomPromptTemplate> {
    let mut by_name: BTreeMap<String, CustomPromptTemplate> = BTreeMap::new();
    let mut roots: Vec<(PathBuf, ProfileSource)> = Vec::new();
    if let Some(codex_dir) = codex_user_prompts_dir(home_dir) {
        roots.push((codex_dir, ProfileSource::User));
    }
    if let Some(user_dir) = default_user_prompts_dir(home_dir) {
        roots.push((user_dir, ProfileSource::User));
    }
    roots.push((project_prompts_dir(workspace_dir), ProfileSource::Project));

    for (dir, source) in roots {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            })
            .collect();
        files.sort();
        for path in files {
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 256 * 1024 {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("prompt");
            let name = sanitize_prompt_name(stem);
            let (description, description_zh, description_en, body) =
                parse_prompt_markdown(&raw, &name);
            if body.trim().is_empty() {
                continue;
            }
            by_name.insert(
                name.clone(),
                CustomPromptTemplate {
                    name,
                    description,
                    description_zh,
                    description_en,
                    body,
                    source,
                    path,
                },
            );
        }
    }
    by_name.into_values().collect()
}

/// Discovers built-in Cua 2.0 cross-app slash templates overlaid by user and project `.codex/prompts/*.md`.
pub fn discover_custom_prompts_with_builtins(
    workspace_dir: &Path,
    home_dir: Option<&Path>,
) -> Vec<CustomPromptTemplate> {
    let mut by_name: BTreeMap<String, CustomPromptTemplate> = builtin_cua_prompt_templates()
        .into_iter()
        .map(|t| (t.name.clone(), t))
        .collect();
    for disk_tmpl in discover_custom_prompts(workspace_dir, home_dir) {
        by_name.insert(disk_tmpl.name.clone(), disk_tmpl);
    }
    by_name.into_values().collect()
}

pub fn expand_prompt_template(body: &str, arguments: &str) -> String {
    cua_templates::expand_structured_or_plain_template(body, arguments)
}

pub fn save_custom_prompt(
    workspace_dir: &Path,
    name: &str,
    description: &str,
    body: &str,
) -> Result<PathBuf> {
    let slug = sanitize_prompt_name(name);
    let trimmed_body = body.trim();
    anyhow::ensure!(
        !trimmed_body.is_empty(),
        "Prompt template body must not be empty"
    );
    let dir = project_prompts_dir(workspace_dir);
    let canon_ws = std::fs::canonicalize(workspace_dir)?;
    std::fs::create_dir_all(&dir)?;
    anyhow::ensure!(
        !std::fs::symlink_metadata(&dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
            && std::fs::canonicalize(&dir)?.starts_with(&canon_ws),
        "Prompts directory escapes workspace"
    );
    let path = dir.join(format!("{slug}.md"));
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        anyhow::ensure!(
            !meta.file_type().is_symlink(),
            "Refusing to overwrite symlink prompt {}",
            path.display()
        );
    }
    let desc_line = if description.trim().is_empty() {
        slug.clone()
    } else {
        description.trim().replace('\n', " ")
    };
    let content = format!(
        "---\ndescription: \"{}\"\n---\n\n{}\n",
        desc_line.replace('"', "\\\""),
        trimmed_body
    );
    let nonce: u64 = rand::random();
    let stage = dir.join(format!(".tmp-{slug}-{}-{nonce:016x}", std::process::id()));
    let write_res = (|| -> Result<()> {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&stage);
        return Err(err);
    }
    std::fs::rename(&stage, &path)?;
    Ok(path)
}

pub fn delete_custom_prompt(path: &Path) -> Result<()> {
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

pub fn save_workspace_prompt_template(
    workspace_dir: &Path,
    name: &str,
    description: &str,
    body: &str,
) -> Result<PathBuf> {
    save_custom_prompt(workspace_dir, name, description, body)
}

/// Extracts ordered, deduplicated `{{var_name}}` placeholders from a prompt body.
pub fn extract_template_variables(body: &str) -> Vec<String> {
    let mut vars = Vec::new();
    let mut rest = body;
    while let Some(open_idx) = rest.find("{{") {
        let after_open = &rest[open_idx + 2..];
        let Some(close_idx) = after_open.find("}}") else {
            break;
        };
        let raw_name = after_open[..close_idx].trim();
        if !raw_name.is_empty()
            && raw_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            && !vars.iter().any(|existing| existing == raw_name)
        {
            vars.push(raw_name.to_string());
        }
        rest = &after_open[close_idx + 2..];
    }
    vars
}

/// Renders a prompt template by substituting `{{var}}` placeholders from `vars` in a single pass.
pub fn render_prompt_template(
    body: &str,
    vars: &std::collections::HashMap<String, String>,
) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(open_idx) = rest.find("{{") {
        out.push_str(&rest[..open_idx]);
        let after_open = &rest[open_idx + 2..];
        let Some(close_idx) = after_open.find("}}") else {
            out.push_str(&rest[open_idx..]);
            rest = "";
            break;
        };
        let raw_key = &after_open[..close_idx];
        let trimmed_key = raw_key.trim();
        if let Some(val) = vars.get(raw_key).or_else(|| vars.get(trimmed_key)) {
            out.push_str(val);
            rest = &after_open[close_idx + 2..];
        } else {
            out.push_str("{{");
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}

pub fn migrate_codex_prompts_to_managed(
    external_codex_home: &Path,
    managed_prompts_dir: &Path,
) -> Result<usize> {
    let src_dir = external_codex_home.join("prompts");
    let Ok(rd) = std::fs::read_dir(&src_dir) else {
        return Ok(0);
    };
    std::fs::create_dir_all(managed_prompts_dir)?;
    let mut copied = 0usize;
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            if entry.metadata().map(|m| m.len()).unwrap_or(0) > 256 * 1024 {
                continue;
            }
            if let Some(fname) = path.file_name() {
                std::fs::copy(&path, managed_prompts_dir.join(fname))?;
                copied += 1;
            }
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_prompts_roundtrip_override_and_expand_arguments() {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();

        let user_dir = default_user_prompts_dir(Some(home.path())).unwrap();
        std::fs::create_dir_all(&user_dir).unwrap();
        std::fs::write(
            user_dir.join("review-pr.md"),
            "---\ndescription: User review\n---\nUser body",
        )
        .unwrap();

        let codex_dir = codex_user_prompts_dir(Some(home.path())).unwrap();
        std::fs::create_dir_all(&codex_dir).unwrap();
        std::fs::write(
            codex_dir.join("codex-audit.md"),
            "---\ndescription: Global Codex audit\n---\nAudit everything.",
        )
        .unwrap();

        let saved_path = save_custom_prompt(
            ws.path(),
            "/review-pr",
            "Project strict review",
            "Review changes focusing on: $ARGUMENTS",
        )
        .unwrap();

        let list = discover_custom_prompts(ws.path(), Some(home.path()));
        assert_eq!(list.len(), 2);
        assert!(list
            .iter()
            .any(|p| p.name == "codex-audit" && p.source == ProfileSource::User));
        let review = list.iter().find(|p| p.name == "review-pr").unwrap();
        assert_eq!(review.source, ProfileSource::Project);
        assert_eq!(review.description, "Project strict review");
        assert_eq!(
            expand_prompt_template(&review.body, "security & panics"),
            "Review changes focusing on: security & panics"
        );
        assert_eq!(
            expand_prompt_template("Plain template", "extra note"),
            "Plain template\n\nextra note"
        );

        delete_custom_prompt(&saved_path).unwrap();
        let after = discover_custom_prompts(ws.path(), Some(home.path()));
        let after_review = after.iter().find(|p| p.name == "review-pr").unwrap();
        assert_eq!(after_review.source, ProfileSource::User);
    }

    #[test]
    fn migrates_codex_prompts_to_managed_and_survives_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        let ext_codex = home.join(".codex");
        let ext_prompts = ext_codex.join("prompts");
        std::fs::create_dir_all(&ext_prompts).unwrap();
        std::fs::write(
            ext_prompts.join("release.md"),
            "---\ndescription: Release checklist\n---\nCheck tag and changelog.",
        )
        .unwrap();

        let managed_prompts = default_user_prompts_dir(Some(&home)).unwrap();
        let copied = migrate_codex_prompts_to_managed(&ext_codex, &managed_prompts).unwrap();
        assert_eq!(copied, 1);

        std::fs::remove_dir_all(&ext_codex).unwrap();
        let list = discover_custom_prompts(&ws, Some(&home));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "release");
        assert!(list[0].path.starts_with(&managed_prompts));
    }

    #[test]
    fn custom_prompts_support_bilingual_descriptions() {
        let ws = tempfile::tempdir().unwrap();
        let dir = project_prompts_dir(ws.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("pr-summary.md"),
            "---\ndescription: Summarize PR\ndescription_zh: 生成规范的 PR 变更总结\ndescription_en: Summarize PR changes cleanly\n---\nSummarize $ARGUMENTS",
        )
        .unwrap();

        let list = discover_custom_prompts(ws.path(), None);
        assert_eq!(list.len(), 1);
        assert_eq!(
            list[0].localized_description(true),
            "生成规范的 PR 变更总结"
        );
        assert_eq!(
            list[0].localized_description(false),
            "Summarize PR changes cleanly"
        );
    }

    #[test]
    fn render_prompt_template_is_single_pass() {
        let mut vars = std::collections::HashMap::new();
        vars.insert("a".into(), "{{b}}".into());
        vars.insert("b".into(), "SECRET".into());
        assert_eq!(render_prompt_template("val={{a}}", &vars), "val={{b}}");
    }

    #[test]
    fn builtin_cua_templates_cover_pipeline_expand_kv_and_allow_project_override() {
        let builtins = builtin_cua_prompt_templates();
        assert_eq!(builtins.len(), 4);
        for tmpl in &builtins {
            assert!(tmpl.is_builtin());
            assert!(tmpl.requires_cua_skill());
            for step in [
                "get_window_state",
                "set_value",
                "invoke_menu",
                "verify_state",
            ] {
                assert!(
                    tmpl.body.contains(step),
                    "Template {} missing step {step}",
                    tmpl.name
                );
            }
        }

        let bridge = builtins.iter().find(|t| t.name == "cua-bridge").unwrap();
        let expanded = expand_prompt_template(
            &bridge.body,
            r#"source_app="Notes" target_app="Slack" menu_path="File > Save Draft" expected_state="Draft saved" Sync release checklist"#,
        );
        assert!(expanded.contains("Source Application: Notes"));
        assert!(expanded.contains("Target Application: Slack"));
        assert!(expanded.contains("Target Commit Menu Path: File > Save Draft"));
        assert!(expanded.contains("Expected Terminal State: Draft saved"));
        assert!(expanded.contains("Task Instructions: Sync release checklist"));

        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let merged = discover_custom_prompts_with_builtins(ws.path(), Some(home.path()));
        assert_eq!(merged.len(), 4);

        let written = install_builtin_cua_prompts(ws.path()).unwrap();
        assert_eq!(written.len(), 4);
        let written_again = install_builtin_cua_prompts(ws.path()).unwrap();
        assert!(written_again.is_empty());

        save_custom_prompt(
            ws.path(),
            "cua-bridge",
            "Custom project bridge",
            "Custom bridge get_window_state -> set_value -> invoke_menu -> verify_state: $ARGUMENTS",
        )
        .unwrap();
        let overridden = discover_custom_prompts_with_builtins(ws.path(), Some(home.path()));
        let custom_bridge = overridden.iter().find(|t| t.name == "cua-bridge").unwrap();
        assert!(!custom_bridge.is_builtin());
        assert_eq!(custom_bridge.description, "Custom project bridge");
    }
}
