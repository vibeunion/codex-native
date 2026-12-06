use super::{parse_skill_markdown_frontmatter, Skill, SkillCategory};
use cnx_protocol::paths::read_contained_utf8;
use cnx_protocol::util::slugify;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn discover_skills(workspace_dir: &Path, user_home: Option<&Path>) -> Vec<Skill> {
    let mut by_id: BTreeMap<String, Skill> = BTreeMap::new();
    let mut roots: Vec<(PathBuf, PathBuf)> = Vec::new();

    if let Some(home) = user_home {
        for rel in [
            ".codex/skills",
            ".agents/skills",
            ".zcode/skills",
            ".codex-native/skills",
        ] {
            roots.push((home.to_path_buf(), home.join(rel)));
        }
    }
    for rel in [
        ".codex/skills",
        ".agents/skills",
        ".zcode/skills",
        ".codex-native/skills",
    ] {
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
            let parsed = parse_skill_markdown_frontmatter(&content, &folder_name);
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

#[cfg(test)]
mod tests {
    use super::discover_skills;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn discovers_skills_across_workspace_and_home() {
        let ws = tempdir().unwrap();
        let home = tempdir().unwrap();
        let skill_dir = ws.path().join(".agents/skills/rust-check");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: Rust Check\ndescription: Run cargo check cleanly.\n---\nRun cargo check.",
        )
        .unwrap();

        let skills = discover_skills(ws.path(), Some(home.path()));
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "Rust Check");
    }
}
