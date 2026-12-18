use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use cnx_mcp::McpServerConfig;
use cnx_policy::hooks::HookConfig;
use cnx_providers::codex_config::default_managed_data_dir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginUserConfigFieldType {
    #[default]
    String,
    Number,
    Boolean,
    Directory,
    File,
}

impl PluginUserConfigFieldType {
    pub fn from_manifest_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "number" | "integer" | "float" => Self::Number,
            "boolean" | "bool" => Self::Boolean,
            "directory" | "dir" | "folder" => Self::Directory,
            "file" | "path" => Self::File,
            _ => Self::String,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Directory => "directory",
            Self::File => "file",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginUserConfigField {
    pub key: String,
    pub title: String,
    pub description: String,
    pub field_type: PluginUserConfigFieldType,
    pub default_value: Option<String>,
    pub required: bool,
    pub sensitive: bool,
}

pub fn parse_plugin_user_config(manifest_val: &Value) -> Vec<PluginUserConfigField> {
    let Some(obj) = manifest_val
        .get("userConfig")
        .or_else(|| manifest_val.get("user_config"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut fields = Vec::with_capacity(obj.len());
    for (key, spec) in obj {
        let Some(spec_obj) = spec.as_object() else {
            continue;
        };
        let key_trimmed = key.trim();
        if key_trimmed.is_empty() {
            continue;
        }
        let field_type = spec_obj
            .get("type")
            .and_then(Value::as_str)
            .map(PluginUserConfigFieldType::from_manifest_str)
            .unwrap_or_default();
        let title = spec_obj
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(key_trimmed)
            .to_string();
        let description = spec_obj
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let default_value = spec_obj.get("default").and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Bool(b) => Some(b.to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });
        let required = spec_obj
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sensitive = spec_obj
            .get("sensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        fields.push(PluginUserConfigField {
            key: key_trimmed.to_string(),
            title,
            description,
            field_type,
            default_value,
            required,
            sensitive,
        });
    }
    fields
}

pub fn resolve_plugin_data_dir(plugin_id: &str, fallback_root: &Path) -> PathBuf {
    let safe_id: String = plugin_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if let Some(base) = default_managed_data_dir() {
        base.join("plugin-data").join(safe_id)
    } else {
        fallback_root.join(".plugin-data").join(safe_id)
    }
}

pub fn expand_plugin_template_vars(
    raw: &str,
    plugin_root: &Path,
    plugin_data_dir: &Path,
    schema: &[PluginUserConfigField],
    user_values: Option<&HashMap<String, String>>,
) -> String {
    if !raw.contains("${") {
        return raw.to_string();
    }
    let root_str = plugin_root.to_string_lossy();
    let data_str = plugin_data_dir.to_string_lossy();
    let mut out = raw
        .replace("${CODEX_PLUGIN_ROOT}", root_str.as_ref())
        .replace("${CNX_PLUGIN_ROOT}", root_str.as_ref())
        .replace("${CLAUDE_PLUGIN_ROOT}", root_str.as_ref())
        .replace("${PLUGIN_ROOT}", root_str.as_ref())
        .replace("${CODEX_PLUGIN_DATA}", data_str.as_ref())
        .replace("${CNX_PLUGIN_DATA}", data_str.as_ref());

    for field in schema {
        let token = format!("${{user_config.{}}}", field.key);
        if out.contains(&token) {
            let resolved = user_values
                .and_then(|m| m.get(&field.key))
                .filter(|v| !v.is_empty())
                .or(field.default_value.as_ref())
                .map(String::as_str)
                .unwrap_or("");
            out = out.replace(&token, resolved);
        }
    }
    if let Some(map) = user_values {
        for (k, v) in map {
            let token = format!("${{user_config.{k}}}");
            if out.contains(&token) {
                out = out.replace(&token, v);
            }
        }
    }
    out
}

pub fn apply_plugin_user_config_to_mcp(
    srv: &mut McpServerConfig,
    plugin_root: &Path,
    plugin_data_dir: &Path,
    schema: &[PluginUserConfigField],
    user_values: Option<&HashMap<String, String>>,
) {
    srv.command = expand_plugin_template_vars(
        &srv.command,
        plugin_root,
        plugin_data_dir,
        schema,
        user_values,
    );
    for arg in &mut srv.args {
        *arg = expand_plugin_template_vars(arg, plugin_root, plugin_data_dir, schema, user_values);
    }
    srv.url = expand_plugin_template_vars(
        &srv.url,
        plugin_root,
        plugin_data_dir,
        schema,
        user_values,
    );
    for val in srv.env.values_mut() {
        *val = expand_plugin_template_vars(val, plugin_root, plugin_data_dir, schema, user_values);
    }
    for val in srv.headers.values_mut() {
        *val = expand_plugin_template_vars(val, plugin_root, plugin_data_dir, schema, user_values);
    }
}

pub fn apply_plugin_user_config_to_hook(
    hook: &mut HookConfig,
    plugin_root: &Path,
    plugin_data_dir: &Path,
    schema: &[PluginUserConfigField],
    user_values: Option<&HashMap<String, String>>,
) {
    hook.command = expand_plugin_template_vars(
        &hook.command,
        plugin_root,
        plugin_data_dir,
        schema,
        user_values,
    );
    if let Some(win_cmd) = &mut hook.command_windows {
        *win_cmd =
            expand_plugin_template_vars(win_cmd, plugin_root, plugin_data_dir, schema, user_values);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_user_config_and_expands_plugin_and_user_config_tokens() {
        let manifest: Value = serde_json::json!({
            "name": "ios-simulator",
            "userConfig": {
                "api_key": {
                    "title": "API Key",
                    "type": "string",
                    "required": true,
                    "sensitive": true
                },
                "default_device": {
                    "title": "Default Device",
                    "type": "string",
                    "default": "iPhone 16"
                },
                "verbose": {
                    "type": "boolean",
                    "default": false
                }
            }
        });
        let fields = parse_plugin_user_config(&manifest);
        assert_eq!(fields.len(), 3);
        let api_f = fields.iter().find(|f| f.key == "api_key").unwrap();
        assert!(api_f.required && api_f.sensitive);
        let dev_f = fields.iter().find(|f| f.key == "default_device").unwrap();
        assert_eq!(dev_f.default_value.as_deref(), Some("iPhone 16"));

        let mut user_vals = HashMap::new();
        user_vals.insert("api_key".to_string(), "sk-test-123".to_string());
        let root = Path::new("/opt/plugins/ios-sim");
        let data = Path::new("/var/data/ios-sim");
        let expanded = expand_plugin_template_vars(
            "${CNX_PLUGIN_ROOT}/run.sh --data ${CNX_PLUGIN_DATA} --dev \"${user_config.default_device}\" --key ${user_config.api_key}",
            root,
            data,
            &fields,
            Some(&user_vals),
        );
        assert_eq!(
            expanded,
            "/opt/plugins/ios-sim/run.sh --data /var/data/ios-sim --dev \"iPhone 16\" --key sk-test-123"
        );
    }
}
