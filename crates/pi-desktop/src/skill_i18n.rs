//! Bilingual translation cache and LLM translator for single-language external skills.
#![allow(dead_code)]

use anyhow::Context as _;
use pi_agent_core::skills::{DiskSkillEntry, Skill, SkillRegistry};
use pi_agent_core::Message;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SkillTranslationEntry {
    pub fingerprint: u64,
    pub name_zh: String,
    pub name_en: String,
    pub description_zh: String,
    pub description_en: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SkillTranslationCache {
    pub entries: HashMap<String, SkillTranslationEntry>,
}

/// Computes an FNV-1a 64-bit fingerprint over raw skill metadata so edits invalidate stale cache entries.
pub fn skill_fingerprint(
    name: &str,
    name_en: &str,
    description: &str,
    description_en: &str,
) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for part in [name, name_en, description, description_en] {
        for byte in part.trim().as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0x1f;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

impl SkillTranslationCache {
    pub fn cache_path() -> PathBuf {
        crate::desktop_state::state_root().join("skill_i18n_cache.json")
    }

    pub fn load() -> Self {
        Self::load_from_path(&Self::cache_path())
    }

    pub fn load_from_path(path: &Path) -> Self {
        use std::io::Read as _;
        const MAX_SKILL_I18N_CACHE_BYTES: usize = 4 * 1024 * 1024;
        let Ok(meta) = fs::symlink_metadata(path) else {
            return Self::default();
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Self::default();
        }
        let Ok(file) = fs::File::open(path) else {
            return Self::default();
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_SKILL_I18N_CACHE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() > MAX_SKILL_I18N_CACHE_BYTES
        {
            return Self::default();
        }
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        self.save_to_path(&Self::cache_path())
    }

    pub fn save_to_path(&self, path: &Path) -> anyhow::Result<()> {
        let parent = path
            .parent()
            .context("skill_i18n cache path has no parent")?;
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        let encoded = serde_json::to_vec_pretty(self)?;
        let temp = parent.join(format!(
            "skill_i18n_cache.{}.tmp",
            crate::desktop_state::new_id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        let written = (|| -> anyhow::Result<()> {
            file.write_all(&encoded)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = fs::remove_file(temp);
        }
        written
    }

    pub fn apply_to_registry(&self, registry: &mut SkillRegistry) {
        for skill in registry.skills_mut() {
            if !skill.needs_localization() {
                continue;
            }
            let fp = skill_fingerprint(
                &skill.name,
                &skill.name_en,
                &skill.description,
                &skill.description_en,
            );
            if let Some(entry) = self.entries.get(&skill.id) {
                if entry.fingerprint == fp {
                    if !entry.name_zh.trim().is_empty() {
                        skill.name = entry.name_zh.trim().to_string();
                    }
                    if !entry.name_en.trim().is_empty() {
                        skill.name_en = entry.name_en.trim().to_string();
                    }
                    if !entry.description_zh.trim().is_empty() {
                        skill.description = entry.description_zh.trim().to_string();
                    }
                    if !entry.description_en.trim().is_empty() {
                        skill.description_en = entry.description_en.trim().to_string();
                    }
                }
            }
        }
    }

    pub fn apply_to_disk_entries(&self, entries: &mut [DiskSkillEntry]) {
        for disk in entries {
            if !disk.needs_localization() {
                continue;
            }
            let fp = skill_fingerprint(
                &disk.name,
                &disk.name_en,
                &disk.description,
                &disk.description_en,
            );
            if let Some(entry) = self.entries.get(&disk.id) {
                if entry.fingerprint == fp {
                    if !entry.name_zh.trim().is_empty() {
                        disk.name = entry.name_zh.trim().to_string();
                    }
                    if !entry.name_en.trim().is_empty() {
                        disk.name_en = entry.name_en.trim().to_string();
                    }
                    if !entry.description_zh.trim().is_empty() {
                        disk.description = entry.description_zh.trim().to_string();
                    }
                    if !entry.description_en.trim().is_empty() {
                        disk.description_en = entry.description_en.trim().to_string();
                    }
                }
            }
        }
    }

    pub fn lookup_or_fallback<'a>(
        &'a self,
        cache_key: &str,
        raw_name: &'a str,
        raw_desc: &'a str,
        chinese: bool,
    ) -> (&'a str, &'a str) {
        let fp = skill_fingerprint(raw_name, raw_name, raw_desc, raw_desc);
        if let Some(entry) = self.entries.get(cache_key) {
            if entry.fingerprint == fp {
                let name = if chinese {
                    if entry.name_zh.trim().is_empty() {
                        raw_name
                    } else {
                        entry.name_zh.trim()
                    }
                } else if entry.name_en.trim().is_empty() {
                    raw_name
                } else {
                    entry.name_en.trim()
                };
                let desc = if chinese {
                    if entry.description_zh.trim().is_empty() {
                        raw_desc
                    } else {
                        entry.description_zh.trim()
                    }
                } else if entry.description_en.trim().is_empty() {
                    raw_desc
                } else {
                    entry.description_en.trim()
                };
                return (name, desc);
            }
        }
        (raw_name, raw_desc)
    }

    pub fn collect_plugin_targets(
        &self,
        plugins: &[pi_agent_core::DiscoveredCodexPlugin],
    ) -> Vec<SkillTranslationInput> {
        plugins
            .iter()
            .filter_map(|plugin| {
                let raw_name = plugin
                    .manifest
                    .interface
                    .as_ref()
                    .and_then(|i| i.display_name.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&plugin.name)
                    .trim();
                let raw_desc = plugin
                    .manifest
                    .interface
                    .as_ref()
                    .and_then(|i| i.short_description.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&plugin.manifest.description)
                    .trim();
                if raw_desc.is_empty() {
                    return None;
                }
                let key = format!("plugin:{}", plugin.id);
                let fp = skill_fingerprint(raw_name, raw_name, raw_desc, raw_desc);
                if matches!(self.entries.get(&key), Some(entry) if entry.fingerprint == fp) {
                    return None;
                }
                Some(SkillTranslationInput {
                    id: key,
                    fingerprint: fp,
                    raw_name: raw_name.to_string(),
                    raw_description: raw_desc.to_string(),
                    body_excerpt: format!(
                        "Codex plugin `{}` ({} skills, {} MCP servers)",
                        plugin.id,
                        plugin.skills.len(),
                        plugin.mcp_servers.len()
                    ),
                })
            })
            .collect()
    }

    pub fn collect_mcp_targets(
        &self,
        entries: &[pi_agent_core::mcp::McpCatalogEntry],
    ) -> Vec<SkillTranslationInput> {
        entries
            .iter()
            .filter(|entry| entry.needs_localization())
            .filter_map(|entry| {
                let raw_name = entry.config.name.trim();
                let raw_desc = entry.description.trim();
                if raw_desc.is_empty() {
                    return None;
                }
                let key = format!("mcp:{}", entry.config.id);
                let fp = skill_fingerprint(raw_name, raw_name, raw_desc, raw_desc);
                if matches!(self.entries.get(&key), Some(cached) if cached.fingerprint == fp) {
                    return None;
                }
                Some(SkillTranslationInput {
                    id: key,
                    fingerprint: fp,
                    raw_name: raw_name.to_string(),
                    raw_description: raw_desc.to_string(),
                    body_excerpt: format!("MCP server command: {}", entry.config.command),
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillTranslationInput {
    pub id: String,
    #[serde(skip_serializing)]
    pub fingerprint: u64,
    #[serde(rename = "name")]
    pub raw_name: String,
    #[serde(rename = "description")]
    pub raw_description: String,
    #[serde(rename = "excerpt")]
    pub body_excerpt: String,
}

fn build_target(skill: &Skill) -> SkillTranslationInput {
    let excerpt: String = skill
        .localized_instructions(false)
        .chars()
        .take(400)
        .collect();
    SkillTranslationInput {
        id: skill.id.clone(),
        fingerprint: skill_fingerprint(
            &skill.name,
            &skill.name_en,
            &skill.description,
            &skill.description_en,
        ),
        raw_name: skill.name.clone(),
        raw_description: skill.description.clone(),
        body_excerpt: excerpt,
    }
}

pub fn collect_untranslated_targets(
    skills: &[Skill],
    cache: &SkillTranslationCache,
) -> Vec<SkillTranslationInput> {
    skills
        .iter()
        .filter(|skill| skill.needs_localization())
        .filter(|skill| {
            let fp = skill_fingerprint(
                &skill.name,
                &skill.name_en,
                &skill.description,
                &skill.description_en,
            );
            !matches!(cache.entries.get(&skill.id), Some(entry) if entry.fingerprint == fp)
        })
        .map(build_target)
        .collect()
}

pub fn collect_single_target(skill: &Skill) -> Option<SkillTranslationInput> {
    if skill.is_builtin() {
        return None;
    }
    Some(build_target(skill))
}

pub fn count_untranslated(skills: &[Skill], cache: &SkillTranslationCache) -> usize {
    skills
        .iter()
        .filter(|skill| skill.needs_localization())
        .filter(|skill| {
            let fp = skill_fingerprint(
                &skill.name,
                &skill.name_en,
                &skill.description,
                &skill.description_en,
            );
            !matches!(cache.entries.get(&skill.id), Some(entry) if entry.fingerprint == fp)
        })
        .count()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct TranslatedSkillItem {
    pub id: String,
    pub name_zh: String,
    pub name_en: String,
    pub description_zh: String,
    pub description_en: String,
}

pub fn build_translation_messages(batch: &[SkillTranslationInput]) -> Vec<Message> {
    let system_prompt = "\
You localize developer agent skills into concise Chinese and English metadata.\n\
Output ONLY a valid JSON array with no markdown prose or commentary.\n\
Each item must match:\n\
{\n\
  \"id\": \"<exact input id>\",\n\
  \"name_zh\": \"<concise Chinese title, <= 16 Chinese chars>\",\n\
  \"name_en\": \"<concise English title>\",\n\
  \"description_zh\": \"<one concise Chinese sentence explaining what the skill does and when to use it>\",\n\
  \"description_en\": \"<one concise English sentence explaining what the skill does and when to use it>\"\n\
}\n\
Keep technical identifiers/CLI names clear, and make descriptions immediately understandable to users.";

    let payload = serde_json::to_string_pretty(batch).unwrap_or_else(|_| "[]".into());
    vec![
        Message::system(system_prompt.to_string()),
        Message::user(format!("Translate these skills:\n{payload}")),
    ]
}

fn strip_code_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
        if let Some(end) = after_lang.rfind("```") {
            return after_lang[..end].trim();
        }
        return after_lang.trim();
    }
    trimmed
}

pub fn parse_translation_response(raw: &str) -> anyhow::Result<Vec<TranslatedSkillItem>> {
    let stripped = strip_code_fences(raw);
    let json_slice = match (stripped.find('['), stripped.rfind(']')) {
        (Some(start), Some(end)) if end >= start => &stripped[start..=end],
        _ => anyhow::bail!("Translation response did not contain a JSON array"),
    };
    let parsed: Vec<TranslatedSkillItem> =
        serde_json::from_str(json_slice).context("Failed to parse translation JSON array")?;
    Ok(parsed
        .into_iter()
        .map(|mut item| {
            item.id = item.id.trim().to_string();
            item.name_zh = item.name_zh.trim().to_string();
            item.name_en = item.name_en.trim().to_string();
            item.description_zh = item.description_zh.trim().to_string();
            item.description_en = item.description_en.trim().to_string();
            item
        })
        .filter(|item| {
            !item.id.is_empty()
                && (!item.name_zh.is_empty()
                    || !item.name_en.is_empty()
                    || !item.description_zh.is_empty()
                    || !item.description_en.is_empty())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_agent_core::skills::{DiskSkillScope, SkillCategory};

    fn external_skill(id: &str, name: &str, desc: &str) -> Skill {
        Skill {
            id: id.into(),
            name: name.into(),
            name_en: name.into(),
            category: SkillCategory::General,
            icon: "🧩".into(),
            description: desc.into(),
            description_en: desc.into(),
            system_prompt_snippet: "snippet".into(),
            system_prompt_snippet_en: "snippet".into(),
            cli_examples: Vec::new(),
            source_path: Some(PathBuf::from("/tmp/fake/SKILL.md")),
            plugin_id: None,
        }
    }

    #[test]
    fn cache_roundtrips_and_invalidates_on_fingerprint_change() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("skill_i18n_cache.json");

        let fp = skill_fingerprint(
            "ui-ux-pro-max",
            "ui-ux-pro-max",
            "Design helper",
            "Design helper",
        );
        let mut cache = SkillTranslationCache::default();
        cache.entries.insert(
            "workspace-ui-ux-pro-max".into(),
            SkillTranslationEntry {
                fingerprint: fp,
                name_zh: "UI/UX 设计专家".into(),
                name_en: "UI/UX Pro Max".into(),
                description_zh: "提供界面布局、配色和交互规范建议。".into(),
                description_en: "Provides UI/UX design systems and layout guidance.".into(),
                updated_at: 12345,
            },
        );
        cache.save_to_path(&cache_path).unwrap();

        let loaded = SkillTranslationCache::load_from_path(&cache_path);
        assert_eq!(loaded, cache);

        let mut reg = SkillRegistry::new();
        reg.register(external_skill(
            "workspace-ui-ux-pro-max",
            "ui-ux-pro-max",
            "Design helper",
        ));
        loaded.apply_to_registry(&mut reg);
        let applied = reg.get("workspace-ui-ux-pro-max").unwrap();
        assert_eq!(applied.localized_name(true), "UI/UX 设计专家");
        assert_eq!(applied.localized_name(false), "UI/UX Pro Max");
        assert_eq!(
            applied.localized_description(true),
            "提供界面布局、配色和交互规范建议。"
        );

        // Changed description changes fingerprint and invalidates cache application
        let mut reg_changed = SkillRegistry::new();
        reg_changed.register(external_skill(
            "workspace-ui-ux-pro-max",
            "ui-ux-pro-max",
            "Updated description",
        ));
        loaded.apply_to_registry(&mut reg_changed);
        let unchanged = reg_changed.get("workspace-ui-ux-pro-max").unwrap();
        assert_eq!(unchanged.localized_name(true), "ui-ux-pro-max");
        assert!(unchanged.needs_localization());
    }

    #[test]
    fn apply_to_registry_and_disk_entries_updates_only_matching_external_skills() {
        let fp = skill_fingerprint("audit", "audit", "Run audit", "Run audit");
        let mut cache = SkillTranslationCache::default();
        cache.entries.insert(
            "workspace-audit".into(),
            SkillTranslationEntry {
                fingerprint: fp,
                name_zh: "安全审计".into(),
                name_en: "Security Audit".into(),
                description_zh: "扫描代码并输出安全隐患检查结果。".into(),
                description_en: "Scans code and reports security findings.".into(),
                updated_at: 1,
            },
        );

        let mut disk_entries = vec![
            DiskSkillEntry {
                id: "workspace-audit".into(),
                name: "audit".into(),
                name_en: "audit".into(),
                description: "Run audit".into(),
                description_en: "Run audit".into(),
                raw_markdown: String::new(),
                file_path: PathBuf::from("/tmp/audit/SKILL.md"),
                scope: DiskSkillScope::Workspace,
            },
            DiskSkillEntry {
                id: "workspace-bilingual".into(),
                name: "双语技能".into(),
                name_en: "Bilingual Skill".into(),
                description: "中文说明".into(),
                description_en: "English desc".into(),
                raw_markdown: String::new(),
                file_path: PathBuf::from("/tmp/bi/SKILL.md"),
                scope: DiskSkillScope::Global,
            },
        ];

        cache.apply_to_disk_entries(&mut disk_entries);
        assert_eq!(disk_entries[0].localized_name(true), "安全审计");
        assert_eq!(
            disk_entries[0].localized_description(true),
            "扫描代码并输出安全隐患检查结果。"
        );
        assert_eq!(disk_entries[1].localized_name(true), "双语技能");
        assert_eq!(disk_entries[1].localized_name(false), "Bilingual Skill");
    }

    #[test]
    fn parse_translation_response_handles_plain_fenced_and_wrapped_json() {
        let plain = r#"[{"id":"workspace-a","name_zh":"技能A","name_en":"Skill A","description_zh":"说明A","description_en":"Desc A"}]"#;
        let fenced = "```json\n[{\"id\":\"workspace-b\",\"name_zh\":\"技能B\",\"name_en\":\"Skill B\",\"description_zh\":\"说明B\",\"description_en\":\"Desc B\"}]\n```";
        let wrapped = "Here are the translations:\n```\n[{\"id\":\"workspace-c\",\"name_zh\":\" 技能C \",\"name_en\":\"Skill C\",\"description_zh\":\"说明C\",\"description_en\":\"Desc C\"},{\"id\":\"\",\"name_zh\":\"skip\",\"name_en\":\"\",\"description_zh\":\"\",\"description_en\":\"\"}]\n```\nDone.";

        let p = parse_translation_response(plain).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].id, "workspace-a");

        let f = parse_translation_response(fenced).unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].name_zh, "技能B");

        let w = parse_translation_response(wrapped).unwrap();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].name_zh, "技能C");
    }

    #[test]
    fn collect_untranslated_targets_skips_builtins_bilingual_and_cached() {
        let mut reg = SkillRegistry::with_builtin_skills();
        reg.register(external_skill("workspace-cached", "cached", "Cached desc"));
        reg.register(external_skill("workspace-raw", "raw", "Raw desc"));
        reg.register(Skill {
            id: "workspace-bi".into(),
            name: "中文".into(),
            name_en: "English".into(),
            category: SkillCategory::General,
            icon: "🧩".into(),
            description: "中文描述".into(),
            description_en: "English desc".into(),
            system_prompt_snippet: "s".into(),
            system_prompt_snippet_en: "s".into(),
            cli_examples: Vec::new(),
            source_path: Some(PathBuf::from("/tmp/bi/SKILL.md")),
            plugin_id: None,
        });

        let mut cache = SkillTranslationCache::default();
        cache.entries.insert(
            "workspace-cached".into(),
            SkillTranslationEntry {
                fingerprint: skill_fingerprint("cached", "cached", "Cached desc", "Cached desc"),
                name_zh: "已缓存".into(),
                name_en: "Cached".into(),
                description_zh: "已缓存描述".into(),
                description_en: "Cached desc".into(),
                updated_at: 1,
            },
        );

        let targets = collect_untranslated_targets(reg.all(), &cache);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id, "workspace-raw");
        assert_eq!(count_untranslated(reg.all(), &cache), 1);
    }

    #[test]
    fn lookup_and_collect_helpers_support_plugins_and_mcp_entries() {
        let mut cache = SkillTranslationCache::default();
        let mcp_entry = pi_agent_core::mcp::McpCatalogEntry {
            category: "GitHub Community".into(),
            category_zh: "GitHub 社区".into(),
            name_zh: String::new(),
            description: "★ 1200 · Fast vector search server".into(),
            description_zh: String::new(),
            env_hints: Vec::new(),
            config: pi_agent_core::mcp::McpServerConfig {
                id: "gh-qdrant-mcp".into(),
                name: "qdrant-mcp".into(),
                command: "npx".into(),
                ..Default::default()
            },
        };
        let targets = cache.collect_mcp_targets(std::slice::from_ref(&mcp_entry));
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id, "mcp:gh-qdrant-mcp");

        cache.entries.insert(
            targets[0].id.clone(),
            SkillTranslationEntry {
                fingerprint: targets[0].fingerprint,
                name_zh: "Qdrant 向量检索".into(),
                name_en: "qdrant-mcp".into(),
                description_zh: "提供高速向量语义检索能力。".into(),
                description_en: "Fast vector search server".into(),
                updated_at: 1,
            },
        );
        assert!(cache
            .collect_mcp_targets(std::slice::from_ref(&mcp_entry))
            .is_empty());
        let (zh_name, zh_desc) = cache.lookup_or_fallback(
            "mcp:gh-qdrant-mcp",
            &mcp_entry.config.name,
            &mcp_entry.description,
            true,
        );
        assert_eq!(zh_name, "Qdrant 向量检索");
        assert_eq!(zh_desc, "提供高速向量语义检索能力。");
    }
}
