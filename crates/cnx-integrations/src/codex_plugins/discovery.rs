use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use cnx_mcp::{parse_mcp_json, McpServerConfig};
use cnx_policy::hooks::{HookConfig, HookEvent, HookKind};
use cnx_providers::codex_config::default_codex_dir;
use cnx_tools::skills::{Skill, SkillCategory};

use super::{
    load_managed_plugins_state, CodexMarketplaceConfig, CodexMarketplaceSourceType,
    CodexPluginCompatibility, CodexPluginInterface, CodexPluginManifest, CodexPluginSnapshot,
    CodexPluginSource, DiscoveredCodexPlugin, PluginExtensionSlotContribution,
};

pub fn discover_default_codex_plugins() -> Option<CodexPluginSnapshot> {
    let dir = default_codex_dir()?;
    if !dir.is_dir() {
        return None;
    }
    Some(discover_codex_plugins(&dir))
}

pub(super) fn slugify(input: &str) -> String {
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
        "item".into()
    } else {
        trimmed
    }
}

pub(super) fn parse_codex_config_plugins_and_marketplaces(
    codex_home: &Path,
) -> (
    HashMap<String, bool>,
    Vec<CodexMarketplaceConfig>,
    Vec<String>,
) {
    let mut enabled_map = HashMap::new();
    let mut marketplaces = Vec::new();
    let mut warnings = Vec::new();

    let config_path = codex_home.join("config.toml");
    let Ok(raw) = fs::read_to_string(&config_path) else {
        return (enabled_map, marketplaces, warnings);
    };
    let doc = match toml::from_str::<toml::Value>(&raw) {
        Ok(d) => d,
        Err(err) => {
            warnings.push(format!("Failed to parse {}: {err}", config_path.display()));
            return (enabled_map, marketplaces, warnings);
        }
    };

    if let Some(plugins_tbl) = doc.get("plugins").and_then(|v| v.as_table()) {
        for (key, val) in plugins_tbl {
            if let Some(enabled) = val.get("enabled").and_then(|v| v.as_bool()) {
                enabled_map.insert(key.clone(), enabled);
            }
        }
    }

    if let Some(mp_tbl) = doc.get("marketplaces").and_then(|v| v.as_table()) {
        for (name, val) in mp_tbl {
            let Some(tbl) = val.as_table() else {
                continue;
            };
            let source_type_str = tbl
                .get("source_type")
                .and_then(|v| v.as_str())
                .unwrap_or("local");
            let source_type = if source_type_str.eq_ignore_ascii_case("git") {
                CodexMarketplaceSourceType::Git
            } else {
                CodexMarketplaceSourceType::Local
            };
            let source = tbl
                .get("source")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let git_ref = tbl
                .get("ref")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let sparse_paths = tbl
                .get("sparse_paths")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let last_updated = tbl
                .get("last_updated")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let last_revision = tbl
                .get("last_revision")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            marketplaces.push(CodexMarketplaceConfig {
                name: name.clone(),
                source_type,
                source,
                git_ref,
                sparse_paths,
                last_updated,
                last_revision,
                source_origin: CodexPluginSource::ExternalCodexHome,
            });
        }
        marketplaces.sort_by(|a, b| a.name.cmp(&b.name));
    }

    (enabled_map, marketplaces, warnings)
}

fn pick_latest_version_dir(plugin_dir: &Path) -> Option<(String, PathBuf)> {
    let entries = fs::read_dir(plugin_dir).ok()?;
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut latest_symlink: Option<(String, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "latest" {
            latest_symlink = Some((name, p));
            continue;
        }
        dirs.push((name, p));
    }
    if dirs.is_empty() {
        return latest_symlink;
    }
    dirs.sort_by(|a, b| compare_semver_like(&a.0, &b.0));
    dirs.pop()
}

fn compare_semver_like(a: &str, b: &str) -> std::cmp::Ordering {
    fn split_semver(s: &str) -> (Vec<u64>, &str) {
        let trimmed = s.trim().trim_start_matches(['v', 'V']);
        let (core, pre) = trimmed.split_once('-').unwrap_or((trimmed, ""));
        let nums = core
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect();
        (nums, pre)
    }
    let (na, pa) = split_semver(a);
    let (nb, pb) = split_semver(b);
    let max_len = na.len().max(nb.len());
    for i in 0..max_len {
        let va = na.get(i).copied().unwrap_or(0);
        let vb = nb.get(i).copied().unwrap_or(0);
        let ord = va.cmp(&vb);
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    match (pa.is_empty(), pb.is_empty()) {
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        _ => pa.cmp(pb).then_with(|| a.cmp(b)),
    }
}

pub(super) fn parse_manifest(root_dir: &Path) -> Option<(CodexPluginManifest, Value)> {
    let candidates = [
        root_dir.join(".codex-plugin").join("plugin.json"),
        root_dir.join(".cnx-plugin").join("plugin.json"),
        root_dir.join("plugin.json"),
    ];
    for path in candidates {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let iface = val.get("interface").and_then(Value::as_object).map(|obj| {
            let str_opt = |k1: &str, k2: &str| {
                obj.get(k1)
                    .or_else(|| obj.get(k2))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            CodexPluginInterface {
                display_name: str_opt("displayName", "display_name"),
                short_description: str_opt("shortDescription", "short_description"),
                long_description: str_opt("longDescription", "long_description"),
                developer_name: str_opt("developerName", "developer_name"),
                category: str_opt("category", "category"),
                brand_color: str_opt("brandColor", "brand_color"),
                default_prompt: obj
                    .get("defaultPrompt")
                    .or_else(|| obj.get("default_prompt"))
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            }
        });
        let manifest = CodexPluginManifest {
            name: val
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            version: val
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("0.0.0")
                .trim()
                .to_string(),
            description: val
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            homepage: val
                .get("homepage")
                .and_then(Value::as_str)
                .map(str::to_string),
            repository: val
                .get("repository")
                .and_then(Value::as_str)
                .map(str::to_string),
            keywords: val
                .get("keywords")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            skills_rel: val
                .get("skills")
                .and_then(Value::as_str)
                .map(str::to_string),
            mcp_servers_rel: val
                .get("mcpServers")
                .and_then(Value::as_str)
                .map(str::to_string),
            apps_rel: val.get("apps").and_then(Value::as_str).map(str::to_string),
            interface: iface,
            user_config: super::parse_plugin_user_config(&val),
            extension_slots: parse_plugin_extension_slots(&val),
        };
        return Some((manifest, val));
    }
    None
}

fn parse_plugin_extension_slots(val: &Value) -> Vec<PluginExtensionSlotContribution> {
    let Some(arr) = val
        .get("extension_slots")
        .or_else(|| val.get("extensionSlots"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr.iter().take(12) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let slot = obj
            .get("slot")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if slot.is_empty() {
            continue;
        }
        let str_field = |k1: &str, k2: &str| {
            obj.get(k1)
                .or_else(|| obj.get(k2))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        out.push(PluginExtensionSlotContribution {
            slot: slot.to_string(),
            title: str_field("title", "label"),
            subtitle: str_field("subtitle", "description"),
            icon: str_field("icon", "icon_name"),
            status_text: str_field("status_text", "statusText"),
            mention_trigger: str_field("mention_trigger", "mentionTrigger"),
            badge_count: obj
                .get("badge_count")
                .or_else(|| obj.get("badgeCount"))
                .and_then(Value::as_u64)
                .map(|n| n.min(999) as u32),
        });
    }
    out
}

fn load_plugin_skills(
    plugin_id: &str,
    marketplace: &str,
    plugin_name: &str,
    root_dir: &Path,
    skills_rel: Option<&str>,
) -> Vec<Skill> {
    let skills_dir = match skills_rel {
        Some(rel) if !rel.trim().is_empty() => {
            let Some(p) = super::resolve_contained_plugin_subpath(root_dir, rel) else {
                return Vec::new();
            };
            p
        }
        _ => match super::resolve_contained_plugin_subpath(root_dir, "skills") {
            Some(p) => p,
            None => return Vec::new(),
        },
    };
    let Ok(rd) = fs::read_dir(&skills_dir) else {
        return Vec::new();
    };
    let mut subdirs: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|ft| ft.is_dir()))
        .map(|e| e.path())
        .collect();
    subdirs.sort();

    let mut out = Vec::new();
    for dir in subdirs {
        let skill_md = dir.join("SKILL.md");
        if fs::symlink_metadata(&skill_md)
            .map(|m| m.file_type().is_symlink() || !m.file_type().is_file())
            .unwrap_or(true)
        {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&skill_md) else {
            continue;
        };
        let folder = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("skill")
            .to_string();
        let parsed = cnx_tools::skills::parse_skill_markdown_frontmatter(&raw, &folder);
        let id = format!(
            "plugin-{}-{}-{}",
            slugify(marketplace),
            slugify(plugin_name),
            slugify(&folder)
        );
        let snippet = format!(
            "### Skill: {} (id: `{id}`, plugin: `{plugin_id}`)\n{}\n(使用 `read_skill` 工具并传入 `id=\"{id}\"` 加载完整说明、脚本与参考文件。)",
            parsed.name_zh, parsed.description_zh
        );
        let snippet_en = format!(
            "### Skill: {} (id: `{id}`, plugin: `{plugin_id}`)\n{}\n(Use tool `read_skill` with `id=\"{id}\"` to load full instructions, scripts, and references.)",
            parsed.name_en, parsed.description_en
        );
        out.push(Skill {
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
            source_path: Some(skill_md),
            plugin_id: Some(plugin_id.to_string()),
        });
    }
    out
}

fn load_plugin_connector_ids(root_dir: &Path, apps_rel: Option<&str>) -> Vec<String> {
    let path = match apps_rel {
        Some(rel) if !rel.trim().is_empty() => {
            let Some(p) = super::resolve_contained_plugin_subpath(root_dir, rel) else {
                return Vec::new();
            };
            p
        }
        _ => match super::resolve_contained_plugin_subpath(root_dir, ".app.json") {
            Some(p) => p,
            None => return Vec::new(),
        },
    };
    if fs::symlink_metadata(&path)
        .map(|m| m.file_type().is_symlink() || !m.file_type().is_file())
        .unwrap_or(true)
    {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(apps_obj) = val.get("apps").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for (k, v) in apps_obj {
        if let Some(id) = v.get("id").and_then(Value::as_str) {
            ids.push(format!("{k}:{id}"));
        } else {
            ids.push(k.clone());
        }
    }
    ids
}

fn load_external_plugin_hooks_json(root_dir: &Path, rel_override: Option<&str>) -> Option<Value> {
    let candidates: Vec<&str> = match rel_override {
        Some(rel) if !rel.trim().is_empty() => vec![rel],
        _ => vec!["hooks.json", "hooks/hooks.json"],
    };
    for rel in candidates {
        let Some(path) = super::resolve_contained_plugin_subpath(root_dir, rel) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > 512 * 1024 {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            return Some(val);
        }
    }
    None
}

fn parse_plugin_hooks(
    plugin_id: &str,
    manifest_val: &Value,
    root_dir: &Path,
) -> (Vec<HookConfig>, bool) {
    let mut hooks = Vec::new();
    let mut uses_node_repl = false;
    let root_str = root_dir.to_string_lossy();
    let manifest_path = {
        let dot_codex = root_dir.join(".codex-plugin").join("plugin.json");
        let dot_plugin = root_dir.join(".cnx-plugin").join("plugin.json");
        if dot_codex.is_file() {
            dot_codex
        } else if dot_plugin.is_file() {
            dot_plugin
        } else {
            root_dir.join("plugin.json")
        }
    };

    let external_hooks_val = match manifest_val.get("hooks") {
        Some(Value::String(rel)) => load_external_plugin_hooks_json(root_dir, Some(rel)),
        None => load_external_plugin_hooks_json(root_dir, None),
        _ => None,
    };
    let hooks_root = external_hooks_val
        .as_ref()
        .or_else(|| manifest_val.get("hooks"));
    let Some(hooks_obj) = hooks_root
        .and_then(|h| h.get("hooks").or(Some(h)))
        .and_then(Value::as_object)
    else {
        return (hooks, false);
    };

    let plugin_data_dir = super::resolve_plugin_data_dir(plugin_id, root_dir);
    let data_str = plugin_data_dir.to_string_lossy();
    let expand_roots = |raw: &str| -> String {
        raw.replace("${CLAUDE_PLUGIN_ROOT}", root_str.as_ref())
            .replace("${CODEX_PLUGIN_ROOT}", root_str.as_ref())
            .replace("${CNX_PLUGIN_ROOT}", root_str.as_ref())
            .replace("${PLUGIN_ROOT}", root_str.as_ref())
            .replace("${CODEX_PLUGIN_DATA}", data_str.as_ref())
            .replace("${CNX_PLUGIN_DATA}", data_str.as_ref())
    };

    for (event_name, entries_val) in hooks_obj {
        let Some(event) = HookEvent::from_name(event_name) else {
            continue;
        };
        let Some(groups) = entries_val.as_array() else {
            continue;
        };
        let default_timeout = if matches!(event, HookEvent::SessionEnd) {
            3
        } else {
            30
        };
        for (g_idx, group) in groups.iter().enumerate() {
            let matcher = group
                .get("matcher")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let Some(inner_hooks) = group.get("hooks").and_then(Value::as_array) else {
                continue;
            };
            for (h_idx, item) in inner_hooks.iter().enumerate() {
                let kind_str = item
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("command");
                let id = format!("plugin-{plugin_id}-{event_name}-{g_idx}-{h_idx}");
                let timeout_secs = item
                    .get("timeout")
                    .or_else(|| item.get("timeout_secs"))
                    .and_then(Value::as_u64)
                    .unwrap_or(default_timeout);
                let async_bg = item.get("async").and_then(Value::as_bool).unwrap_or(false)
                    && event != HookEvent::SessionEnd;
                let block_on_failure = item
                    .get("onFailure")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.eq_ignore_ascii_case("block"))
                    || item
                        .get("block_on_failure")
                        .or_else(|| item.get("blockOnFailure"))
                        .or_else(|| item.get("onFailureBlock"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                let additional_context_limit = item
                    .get("additionalContextLimit")
                    .or_else(|| item.get("additional_context_limit"))
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let status_message = item
                    .get("statusMessage")
                    .or_else(|| item.get("status_message"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let command_windows = item
                    .get("commandWindows")
                    .or_else(|| item.get("command_windows"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(expand_roots);

                if kind_str == "mcp_tool" {
                    let server = item
                        .get("server")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let tool = item
                        .get("tool")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if server.eq_ignore_ascii_case("node_repl") {
                        uses_node_repl = true;
                        continue;
                    }
                    if !server.is_empty() && !tool.is_empty() {
                        hooks.push(HookConfig {
                            id,
                            name: format!("{plugin_id} ({event_name}: {server}.{tool})"),
                            event,
                            tool_matcher: matcher.clone(),
                            timeout_secs,
                            block_on_failure,
                            kind: HookKind::McpTool,
                            mcp_server: Some(server),
                            mcp_tool: Some(tool),
                            mcp_input_template: item.get("input").cloned(),
                            async_bg: false,
                            additional_context_limit,
                            status_message,
                            source_kind: cnx_policy::HookSourceKind::Plugin,
                            source_path: Some(manifest_path.clone()),
                            ..Default::default()
                        });
                    }
                } else if let Some(command) = item
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    hooks.push(HookConfig {
                        id,
                        name: format!("{plugin_id} ({event_name})"),
                        event,
                        tool_matcher: matcher.clone(),
                        command: expand_roots(command),
                        command_windows,
                        timeout_secs,
                        block_on_failure,
                        kind: HookKind::Command,
                        async_bg,
                        additional_context_limit,
                        status_message,
                        source_kind: cnx_policy::HookSourceKind::Plugin,
                        source_path: Some(manifest_path.clone()),
                        ..Default::default()
                    });
                }
            }
        }
    }

    (hooks, uses_node_repl)
}

fn classify_plugin_compatibility(
    marketplace: &str,
    name: &str,
    uses_node_repl: bool,
    skipped_private_mcps: &[String],
    skills: &[Skill],
    mcp_servers: &[McpServerConfig],
    connector_ids: &[String],
) -> CodexPluginCompatibility {
    if marketplace == "openai-bundled" {
        let native_alt = match name {
            "browser" | "chrome" => Some("Native CDP Browser (`browser` tool)"),
            "computer-use" | "unified-computer-use" => {
                Some("Native Desktop Automation (`desktop` tool)")
            }
            "codex-app-tools" => Some("Native Multi-Session & Workflow Tools"),
            _ => None,
        };
        if let Some(alt) = native_alt {
            return CodexPluginCompatibility::HostPrivateReplaced {
                reason: "Relies on ChatGPT.app private host runtime / IPC pipes".into(),
                native_alternative: alt.into(),
            };
        }
    }
    if (uses_node_repl || !skipped_private_mcps.is_empty())
        && skills.is_empty()
        && mcp_servers.is_empty()
    {
        return CodexPluginCompatibility::HostPrivateReplaced {
            reason: "Relies on private Codex host MCP (`node_repl` / `codex_app`)".into(),
            native_alternative: "Native Browser / Desktop / Workflow tools".into(),
        };
    }
    if !connector_ids.is_empty() {
        return CodexPluginCompatibility::PartialConnectorFallback {
            connector_ids: connector_ids.to_vec(),
        };
    }
    CodexPluginCompatibility::Native
}

fn scan_plugins_cache_dir(
    cache_dir: &Path,
    enabled_map: &HashMap<String, bool>,
    source: CodexPluginSource,
    default_enabled_when_missing: bool,
) -> (Vec<DiscoveredCodexPlugin>, Vec<String>) {
    let mut plugins = Vec::new();
    let mut warnings = Vec::new();

    if let Ok(mp_entries) = fs::read_dir(cache_dir) {
        let mut mp_dirs: Vec<PathBuf> = mp_entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        mp_dirs.sort();

        for mp_dir in mp_dirs {
            let marketplace = mp_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string();
            let Ok(plugin_entries) = fs::read_dir(&mp_dir) else {
                continue;
            };
            let mut plugin_dirs: Vec<PathBuf> = plugin_entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            plugin_dirs.sort();

            for plugin_dir in plugin_dirs {
                let folder_plugin_name = plugin_dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("plugin")
                    .to_string();
                let Some((dir_ver, version_dir)) = pick_latest_version_dir(&plugin_dir) else {
                    continue;
                };
                let Some((mut manifest, manifest_val)) = parse_manifest(&version_dir) else {
                    continue;
                };
                if manifest.name.is_empty() {
                    manifest.name = folder_plugin_name.clone();
                }
                if manifest.version.is_empty() || manifest.version == "0.0.0" {
                    manifest.version = dir_ver;
                }
                let plugin_id = format!("{}@{}", manifest.name, marketplace);
                let enabled_in_codex_config = enabled_map
                    .get(&plugin_id)
                    .copied()
                    .unwrap_or(default_enabled_when_missing);

                let skills = load_plugin_skills(
                    &plugin_id,
                    &marketplace,
                    &manifest.name,
                    &version_dir,
                    manifest.skills_rel.as_deref(),
                );

                let mcp_path = match manifest.mcp_servers_rel.as_deref() {
                    Some(rel) if !rel.trim().is_empty() => {
                        super::resolve_contained_plugin_subpath(&version_dir, rel)
                    }
                    _ => super::resolve_contained_plugin_subpath(&version_dir, ".mcp.json"),
                };
                let mut mcp_servers = Vec::new();
                let mut skipped_private_mcps = Vec::new();
                if let Some(mcp_file) = mcp_path.filter(|p| {
                    fs::symlink_metadata(p)
                        .map(|m| !m.file_type().is_symlink() && m.file_type().is_file())
                        .unwrap_or(false)
                }) {
                    if let Ok(raw_mcp) = fs::read_to_string(&mcp_file) {
                        let parsed = parse_mcp_json(
                            &raw_mcp,
                            Some(&version_dir),
                            &format!("codex_plugin:{plugin_id}"),
                        );
                        mcp_servers = parsed.servers;
                        skipped_private_mcps =
                            parsed.skipped_private.into_iter().map(|(n, _)| n).collect();
                    }
                }

                let connector_ids =
                    load_plugin_connector_ids(&version_dir, manifest.apps_rel.as_deref());
                let (hooks, uses_node_repl) =
                    parse_plugin_hooks(&plugin_id, &manifest_val, &version_dir);
                let compatibility = classify_plugin_compatibility(
                    &marketplace,
                    &manifest.name,
                    uses_node_repl,
                    &skipped_private_mcps,
                    &skills,
                    &mcp_servers,
                    &connector_ids,
                );

                let agents_dir = {
                    let cand = version_dir.join("agents");
                    cand.is_dir().then_some(cand)
                };

                plugins.push(DiscoveredCodexPlugin {
                    id: plugin_id,
                    name: manifest.name.clone(),
                    marketplace: marketplace.clone(),
                    version: manifest.version.clone(),
                    root_dir: version_dir,
                    manifest,
                    enabled_in_codex_config,
                    compatibility,
                    skills,
                    mcp_servers,
                    skipped_private_mcps,
                    hooks,
                    agents_dir,
                    source,
                });
            }
        }
    } else if cache_dir.exists() {
        warnings.push(format!("Unable to read {}", cache_dir.display()));
    }

    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    (plugins, warnings)
}

pub fn discover_codex_plugins(codex_home: &Path) -> CodexPluginSnapshot {
    let (enabled_map, marketplaces, mut warnings) =
        parse_codex_config_plugins_and_marketplaces(codex_home);
    let cache_dir = codex_home.join("plugins").join("cache");
    let (plugins, scan_warnings) = scan_plugins_cache_dir(
        &cache_dir,
        &enabled_map,
        CodexPluginSource::ExternalCodexHome,
        false,
    );
    warnings.extend(scan_warnings);
    CodexPluginSnapshot {
        codex_home: codex_home.to_path_buf(),
        marketplaces,
        plugins,
        warnings,
    }
}

pub fn discover_managed_plugins(managed_plugins_root: &Path) -> CodexPluginSnapshot {
    let state = load_managed_plugins_state(managed_plugins_root);
    let cache_dir = managed_plugins_root.join("cache");
    let (plugins, warnings) = scan_plugins_cache_dir(
        &cache_dir,
        &state.enabled,
        CodexPluginSource::ManagedLocal,
        true,
    );
    let mut marketplaces = state.marketplaces;
    for mp in &mut marketplaces {
        mp.source_origin = CodexPluginSource::ManagedLocal;
    }
    marketplaces.sort_by(|a, b| a.name.cmp(&b.name));
    CodexPluginSnapshot {
        codex_home: managed_plugins_root.to_path_buf(),
        marketplaces,
        plugins,
        warnings,
    }
}

pub fn discover_managed_and_external_codex_plugins(
    managed_plugins_root: Option<&Path>,
    external_codex_home: Option<&Path>,
    include_external: bool,
) -> CodexPluginSnapshot {
    let mut plugins_by_id: HashMap<String, DiscoveredCodexPlugin> = HashMap::new();
    let mut marketplaces_by_name: HashMap<String, CodexMarketplaceConfig> = HashMap::new();
    let mut warnings = Vec::new();
    let mut primary_root = PathBuf::new();

    if let Some(ext_home) = external_codex_home.filter(|p| include_external && p.is_dir()) {
        let ext = discover_codex_plugins(ext_home);
        primary_root = ext.codex_home;
        warnings.extend(ext.warnings);
        for mp in ext.marketplaces {
            marketplaces_by_name.insert(mp.name.clone(), mp);
        }
        for p in ext.plugins {
            plugins_by_id.insert(p.id.clone(), p);
        }
    }

    if let Some(managed_root) = managed_plugins_root {
        let managed = discover_managed_plugins(managed_root);
        primary_root = managed.codex_home;
        warnings.extend(managed.warnings);
        for mp in managed.marketplaces {
            marketplaces_by_name.insert(mp.name.clone(), mp);
        }
        for p in managed.plugins {
            plugins_by_id.insert(p.id.clone(), p);
        }
    }

    let mut plugins: Vec<DiscoveredCodexPlugin> = plugins_by_id.into_values().collect();
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    let mut marketplaces: Vec<CodexMarketplaceConfig> =
        marketplaces_by_name.into_values().collect();
    marketplaces.sort_by(|a, b| a.name.cmp(&b.name));

    CodexPluginSnapshot {
        codex_home: primary_root,
        marketplaces,
        plugins,
        warnings,
    }
}

impl CodexPluginSnapshot {
    pub fn is_plugin_effectively_enabled(
        &self,
        plugin: &DiscoveredCodexPlugin,
        overrides: &HashMap<String, bool>,
    ) -> bool {
        if matches!(
            plugin.compatibility,
            CodexPluginCompatibility::HostPrivateReplaced { .. }
        ) {
            return false;
        }
        overrides
            .get(&plugin.id)
            .copied()
            .unwrap_or(plugin.enabled_in_codex_config)
    }

    pub fn active_skills(&self, overrides: &HashMap<String, bool>) -> Vec<Skill> {
        let mut out = Vec::new();
        for p in &self.plugins {
            if self.is_plugin_effectively_enabled(p, overrides) {
                out.extend(p.skills.iter().cloned());
            }
        }
        out
    }

    pub fn active_mcp_servers(&self, overrides: &HashMap<String, bool>) -> Vec<McpServerConfig> {
        self.active_mcp_servers_with_user_configs(overrides, &HashMap::new())
    }

    pub fn active_mcp_servers_with_user_configs(
        &self,
        overrides: &HashMap<String, bool>,
        user_configs: &HashMap<String, HashMap<String, String>>,
    ) -> Vec<McpServerConfig> {
        let mut out = Vec::new();
        for p in &self.plugins {
            if self.is_plugin_effectively_enabled(p, overrides) {
                let data_dir = super::resolve_plugin_data_dir(&p.id, &p.root_dir);
                let vals = user_configs.get(&p.id);
                for srv in &p.mcp_servers {
                    let mut cloned = srv.clone();
                    super::apply_plugin_user_config_to_mcp(
                        &mut cloned,
                        &p.root_dir,
                        &data_dir,
                        &p.manifest.user_config,
                        vals,
                    );
                    out.push(cloned);
                }
            }
        }
        out
    }

    pub fn active_hooks(&self, overrides: &HashMap<String, bool>) -> Vec<HookConfig> {
        self.active_hooks_with_user_configs(overrides, &HashMap::new())
    }

    pub fn active_hooks_with_user_configs(
        &self,
        overrides: &HashMap<String, bool>,
        user_configs: &HashMap<String, HashMap<String, String>>,
    ) -> Vec<HookConfig> {
        let mut out = Vec::new();
        for p in &self.plugins {
            if self.is_plugin_effectively_enabled(p, overrides) {
                let data_dir = super::resolve_plugin_data_dir(&p.id, &p.root_dir);
                let vals = user_configs.get(&p.id);
                for h in &p.hooks {
                    let mut cloned = h.clone();
                    super::apply_plugin_user_config_to_hook(
                        &mut cloned,
                        &p.root_dir,
                        &data_dir,
                        &p.manifest.user_config,
                        vals,
                    );
                    out.push(cloned);
                }
            }
        }
        out
    }

    pub fn active_agent_dirs(&self, overrides: &HashMap<String, bool>) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for p in &self.plugins {
            if self.is_plugin_effectively_enabled(p, overrides) {
                if let Some(dir) = &p.agents_dir {
                    out.push(dir.clone());
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{compare_semver_like, discover_managed_plugins};
    use crate::codex_plugins::install_local_plugins_to_managed;
    use cnx_policy::hooks::{compute_hook_trust_sha256, HookEvent};
    use cnx_policy::HookSourceKind;
    use std::cmp::Ordering;
    use std::path::Path;

    #[test]
    fn compare_semver_like_sorts_numerically_and_ranks_release_above_prerelease() {
        assert_eq!(compare_semver_like("1.10.0", "1.2.0"), Ordering::Greater);
        assert_eq!(
            compare_semver_like("v2.0.0", "2.0.0-alpha.1"),
            Ordering::Greater
        );
        assert_eq!(compare_semver_like("1.2.3", "1.2.3"), Ordering::Equal);
    }

    #[test]
    fn optional_plugin_packs_discover_hooks_metadata_and_pin_script_sha256_even_with_spaces() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let plugins_dir = repo_root.join("plugins");
        let mimosa_src = plugins_dir.join("mimosa-security-guard");

        let tmp = tempfile::tempdir().unwrap();
        // Use a path containing spaces to exercise quote-aware script SHA-256 resolution.
        let managed_root = tmp.path().join("Codex Managed Plugins");
        let outcome =
            install_local_plugins_to_managed(&managed_root, Some("optional-pack"), &mimosa_src)
                .unwrap();
        assert_eq!(
            outcome.installed_plugins,
            vec!["mimosa-security-guard@optional-pack"]
        );

        let snap = discover_managed_plugins(&managed_root);
        assert_eq!(snap.plugins.len(), 1);
        let mimosa = &snap.plugins[0];
        assert_eq!(mimosa.skills.len(), 1);
        assert_eq!(mimosa.hooks.len(), 3);

        let pre_write = mimosa
            .hooks
            .iter()
            .find(|h| h.event == HookEvent::PreToolUse && h.command.contains("pre-write-guard.sh"))
            .expect("pre-write hook");
        assert_eq!(pre_write.source_kind, HookSourceKind::Plugin);
        assert!(pre_write.block_on_failure);
        assert_eq!(pre_write.timeout_secs, 10);
        assert!(pre_write.status_message.is_some());
        assert!(pre_write
            .source_path
            .as_ref()
            .is_some_and(|p| p.ends_with(".codex-plugin/plugin.json")));

        let digest_before = compute_hook_trust_sha256(pre_write, Some(tmp.path()));
        let installed_script = mimosa.root_dir.join("scripts").join("pre-write-guard.sh");
        assert!(installed_script.is_file());
        let mut modified = std::fs::read_to_string(&installed_script).unwrap();
        modified.push_str("\n# disk modification check\n");
        std::fs::write(&installed_script, modified).unwrap();
        let digest_after = compute_hook_trust_sha256(pre_write, Some(tmp.path()));
        assert_ne!(
            digest_before, digest_after,
            "Modifying a plugin hook script on disk must change its SHA-256 trust digest"
        );
    }
}
