use crate::skills::Skill;
use crate::tools::Tool;
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const MAX_SKILL_READ_BYTES: usize = 64 * 1024;
const MAX_LISTED_FILES: usize = 50;
const MAX_SKILL_WALK_DEPTH: usize = 8;
const MAX_SKILL_WALK_DIRS: usize = 128;

fn read_bounded_utf8_file(path: &Path, max_bytes: usize) -> Result<String> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut buf = Vec::with_capacity(max_bytes.min(64 * 1024));
    let read_limit = (max_bytes + 1) as u64;
    (&mut file).take(read_limit).read_to_end(&mut buf)?;
    let mut valid_len = buf.len().min(max_bytes);
    while valid_len > 0 && std::str::from_utf8(&buf[..valid_len]).is_err() {
        // Handle split multi-byte UTF-8 sequence at cap cleanly.
        if valid_len + 4 <= buf.len() {
            break;
        }
        valid_len -= 1;
    }
    let text = String::from_utf8_lossy(&buf[..valid_len]).into_owned();
    if buf.len() > max_bytes {
        Ok(format!(
            "{}\n… [truncated to {} bytes]",
            text.trim(),
            max_bytes
        ))
    } else {
        Ok(truncate_utf8(&text, max_bytes))
    }
}

pub struct ReadSkillTool {
    skills: Vec<Skill>,
}

impl ReadSkillTool {
    pub fn new(skills: Vec<Skill>) -> Self {
        Self { skills }
    }

    fn find_skill(&self, query: &str) -> Option<&Skill> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.skills
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(trimmed))
            .or_else(|| {
                self.skills.iter().find(|s| {
                    s.name.eq_ignore_ascii_case(trimmed) || s.name_en.eq_ignore_ascii_case(trimmed)
                })
            })
    }
}

fn truncate_utf8(raw: &str, max_bytes: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n… [truncated to {} bytes]",
        trimmed[..end].trim_end(),
        max_bytes
    )
}

fn collect_skill_files(skill_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![(skill_dir.to_path_buf(), 0usize)];
    let mut visited_dirs = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_SKILL_WALK_DEPTH || visited_dirs >= MAX_SKILL_WALK_DIRS {
            continue;
        }
        visited_dirs += 1;
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        children.sort();
        for p in children {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if matches!(name, "__pycache__" | ".git" | "node_modules" | ".DS_Store") {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if depth < MAX_SKILL_WALK_DEPTH {
                    stack.push((p, depth + 1));
                }
            } else if meta.is_file() {
                if let Ok(rel) = p.strip_prefix(skill_dir) {
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    if rel_str != "SKILL.md" {
                        out.push(rel_str);
                        if out.len() >= MAX_LISTED_FILES {
                            out.sort();
                            return out;
                        }
                    }
                }
            }
        }
    }
    out.sort();
    out
}

#[async_trait]
impl Tool for ReadSkillTool {
    fn name(&self) -> &str {
        "read_skill"
    }

    fn description(&self) -> &str {
        "Load the complete SKILL.md instructions (or a bundled reference/script file) for an installed workspace or Codex plugin skill."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Skill id (e.g. 'workspace-ui-ux-pro-max' or 'plugin-openai-primary-runtime-pdf-pdf') or exact skill name"
                },
                "relative_file": {
                    "type": "string",
                    "description": "Optional relative path inside the skill directory (e.g. 'references/guide.md' or 'scripts/run.py')"
                }
            },
            "required": ["id"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Missing required parameter 'id'"))?;

        let Some(skill) = self.find_skill(id) else {
            let available: Vec<&str> = self
                .skills
                .iter()
                .filter(|s| s.source_path.is_some())
                .take(20)
                .map(|s| s.id.as_str())
                .collect();
            bail!(
                "Skill '{}' not found. Available disk/plugin skills: {}",
                id,
                if available.is_empty() {
                    "(none)".to_string()
                } else {
                    available.join(", ")
                }
            );
        };

        let rel_file = arguments
            .get("relative_file")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let Some(skill_md_path) = &skill.source_path else {
            if rel_file.is_some() {
                bail!("Built-in skill '{}' has no directory on disk", skill.id);
            }
            let mut out = skill.system_prompt_snippet.clone();
            if !skill.cli_examples.is_empty() {
                out.push_str("\n\n### CLI Examples:\n");
                for ex in &skill.cli_examples {
                    out.push_str(&format!(
                        "- {}: `{}` — {}\n",
                        ex.title, ex.command, ex.description
                    ));
                }
            }
            return Ok(out);
        };

        let skill_dir = skill_md_path
            .parent()
            .context("Skill path has no parent directory")?;
        let canonical_skill_dir = std::fs::canonicalize(skill_dir)
            .with_context(|| format!("Skill directory unavailable: {}", skill_dir.display()))?;

        if let Some(rel) = rel_file {
            let rel_path = Path::new(rel);
            if rel_path.is_absolute()
                || rel_path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                bail!("Path '{rel}' escapes the skill directory");
            }
            let candidate = canonical_skill_dir.join(rel_path);
            let canonical_target = std::fs::canonicalize(&candidate)
                .with_context(|| format!("Skill file not found: {rel}"))?;
            if !canonical_target.starts_with(&canonical_skill_dir) {
                bail!("Path '{rel}' escapes the skill directory");
            }
            let raw = read_bounded_utf8_file(&canonical_target, MAX_SKILL_READ_BYTES)
                .with_context(|| format!("Failed to read UTF-8 skill file: {rel}"))?;
            return Ok(format!("# Skill `{}` file: `{}`\n\n{}", skill.id, rel, raw));
        }

        let canonical_md = std::fs::canonicalize(skill_md_path)
            .with_context(|| format!("SKILL.md not found for '{}'", skill.id))?;
        if !canonical_md.starts_with(&canonical_skill_dir) {
            bail!("SKILL.md path escapes skill directory");
        }
        let raw = read_bounded_utf8_file(&canonical_md, MAX_SKILL_READ_BYTES)
            .with_context(|| format!("Failed to read SKILL.md for '{}'", skill.id))?;
        let bundled = collect_skill_files(&canonical_skill_dir);
        let mut out = format!(
            "# Skill: {} (`{}`)\nDirectory: {}\n\n{}",
            skill.name,
            skill.id,
            canonical_skill_dir.display(),
            raw
        );
        if !bundled.is_empty() {
            out.push_str(
                "\n\n## Bundled Skill Files (call `read_skill` with `relative_file` to inspect):\n",
            );
            for f in bundled {
                out.push_str(&format!("- `{f}`\n"));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::SkillCategory;

    #[tokio::test]
    async fn reads_full_skill_and_bundled_files_and_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "TOP_SECRET").unwrap();

        let skill_dir = dir.path().join("my-skill");
        std::fs::create_dir_all(skill_dir.join("references")).unwrap();
        let skill_md = skill_dir.join("SKILL.md");
        std::fs::write(
            &skill_md,
            "---\nname: My Skill\ndescription: Test skill\n---\nLine 1\nLine 2\nFull body instructions.",
        )
        .unwrap();
        std::fs::write(skill_dir.join("references/guide.md"), "Guide details here.").unwrap();

        let skill = Skill {
            id: "workspace-my-skill".into(),
            name: "My Skill".into(),
            name_en: "My Skill".into(),
            category: SkillCategory::General,
            icon: "🧩".into(),
            description: "Test skill".into(),
            description_en: "Test skill".into(),
            system_prompt_snippet: "Short".into(),
            system_prompt_snippet_en: String::new(),
            cli_examples: Vec::new(),
            source_path: Some(skill_md),
            plugin_id: None,
        };

        let tool = ReadSkillTool::new(vec![skill]);
        let full = tool
            .execute(json!({ "id": "workspace-my-skill" }))
            .await
            .unwrap();
        assert!(full.contains("Full body instructions."));
        assert!(full.contains("references/guide.md"));

        let ref_out = tool
            .execute(json!({ "id": "My Skill", "relative_file": "references/guide.md" }))
            .await
            .unwrap();
        assert!(ref_out.contains("Guide details here."));

        assert!(tool
            .execute(json!({ "id": "workspace-my-skill", "relative_file": "../secret.txt" }))
            .await
            .is_err());

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside.path().join("secret.txt"),
                skill_dir.join("leak.txt"),
            )
            .unwrap();
            assert!(tool
                .execute(json!({ "id": "workspace-my-skill", "relative_file": "leak.txt" }))
                .await
                .is_err());
        }
    }
}
