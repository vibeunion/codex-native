use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn unix_timestamp_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn new_task_id() -> String {
    format!(
        "task-{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

pub fn slugify(input: &str) -> String {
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

fn is_boilerplate_path_segment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    if lower.len() == 2 && lower.as_bytes()[1] == b':' && lower.as_bytes()[0].is_ascii_alphabetic()
    {
        return true;
    }
    matches!(
        lower.as_str(),
        "users"
            | "user"
            | "home"
            | "desktop"
            | "documents"
            | "downloads"
            | "appdata"
            | "local"
            | "roaming"
            | "temp"
            | "tmp"
            | "var"
            | "opt"
            | "workspace"
            | "workspaces"
            | "projects"
            | "repos"
            | "_scripts"
            | "scripts"
    )
}

fn looks_like_filesystem_path(token: &str) -> bool {
    let t = token.trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '(' | ')' | '[' | ']'));
    let bytes = t.as_bytes();
    let is_win_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let is_unc = t.starts_with("\\\\");
    let is_unix = t.starts_with("/Users/")
        || t.starts_with("/home/")
        || t.starts_with("/tmp/")
        || t.starts_with("/var/")
        || t.starts_with("/opt/")
        || t.starts_with("~/");
    is_win_drive || is_unc || is_unix
}

fn compact_path_token(token: &str) -> String {
    let trimmed =
        token.trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | ',' | ';' | '(' | ')'));
    let raw_segs: Vec<&str> = trimmed
        .split(['\\', '/'])
        .filter(|s| !s.is_empty() && *s != "~" && *s != ".")
        .collect();
    if raw_segs.is_empty() {
        return trimmed.to_string();
    }
    let mut start = 0usize;
    if raw_segs.first().is_some_and(|s| {
        s.len() == 2 && s.as_bytes()[1] == b':' && s.as_bytes()[0].is_ascii_alphabetic()
    }) {
        start = 1;
    }
    if raw_segs
        .get(start)
        .is_some_and(|s| s.eq_ignore_ascii_case("users") || s.eq_ignore_ascii_case("home"))
        && raw_segs.len() > start + 2
    {
        start += 2;
    }
    while start + 1 < raw_segs.len() && is_boilerplate_path_segment(raw_segs[start]) {
        start += 1;
    }
    let meaningful: Vec<&str> = raw_segs[start..]
        .iter()
        .copied()
        .filter(|s| !is_boilerplate_path_segment(s))
        .collect();
    let chosen: &[&str] = if meaningful.is_empty() {
        &raw_segs[raw_segs.len().saturating_sub(2)..]
    } else if meaningful.len() >= 2 {
        &meaningful[meaningful.len() - 2..]
    } else {
        &meaningful[..]
    };
    chosen.join("/")
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

fn trim_stray_cjk_trailing_keystroke_noise(text: &str) -> &str {
    let trimmed = text.trim_end();
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    // Strip a lone trailing lowercase ASCII letter stuck directly after >= 3 consecutive CJK
    // characters with no separator (caused by an accidental trailing ASCII keystroke),
    // while keeping multi-letter English tokens, digits, uppercase letters, and punctuation.
    if chars.len() >= 4 {
        let (last_byte_idx, last_ch) = chars[chars.len() - 1];
        if last_ch.is_ascii_lowercase() {
            let prev_three_cjk = chars[chars.len() - 4..chars.len() - 1]
                .iter()
                .all(|(_, ch)| is_cjk_char(*ch));
            if prev_three_cjk {
                return &trimmed[..last_byte_idx];
            }
        }
    }
    trimmed
}

/// Normalizes a raw user prompt or historical session title into a clean,
/// human-readable title by compacting absolute Windows/Unix filesystem paths
/// to their meaningful tail and stripping stray control/trailing typo artifacts.
pub fn clean_session_title_text(raw: &str, max_chars: usize) -> String {
    let max_chars = max_chars.max(8);
    let mut picked_line = "";
    for candidate in raw.lines() {
        let t = candidate.trim();
        if t.is_empty()
            || t.starts_with("```")
            || (t.starts_with('/') && !t.contains(' ') && !looks_like_filesystem_path(t))
        {
            continue;
        }
        picked_line = t;
        break;
    }
    if picked_line.is_empty() {
        picked_line = raw.trim();
    }
    let no_ctrl: String = picked_line.chars().filter(|c| !c.is_control()).collect();
    let stripped = no_ctrl
        .trim_start_matches('#')
        .trim()
        .trim_matches('`')
        .trim();
    if stripped.is_empty() {
        return String::new();
    }

    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in stripped.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            cur.push(ch);
        } else if ch.is_whitespace() && !in_quotes {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let mut rebuilt: Vec<String> = Vec::with_capacity(tokens.len());
    for tok in tokens {
        if looks_like_filesystem_path(&tok) {
            let compact = compact_path_token(&tok);
            if !compact.is_empty() {
                rebuilt.push(compact);
            }
        } else {
            rebuilt.push(tok);
        }
    }
    let joined = rebuilt.join(" ");
    let base_str = if joined.trim().is_empty() {
        stripped
    } else {
        joined.trim()
    };
    let final_str = trim_stray_cjk_trailing_keystroke_noise(base_str);

    let mut chars = final_str.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

pub fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    haystack.to_lowercase().contains(needle_lower)
}

/// Validates a JSON value against a practical JSON Schema subset (`type`, `required`, `properties`, `items`, `enum`, `additionalProperties`).
pub fn validate_json_against_schema(value: &Value, schema: &Value) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    validate_node("$", value, schema, &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn json_type_matches(expected: &str, value: &Value) -> bool {
    match expected {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn validate_node(path: &str, value: &Value, schema: &Value, errors: &mut Vec<String>) {
    if let Some(expected_type) = schema.get("type") {
        let valid = match expected_type {
            Value::String(s) => json_type_matches(s, value),
            Value::Array(arr) => arr
                .iter()
                .filter_map(Value::as_str)
                .any(|t| json_type_matches(t, value)),
            _ => true,
        };
        if !valid {
            errors.push(format!("{path}: type mismatch (expected {expected_type})"));
            return;
        }
    }
    if let Some(enum_vals) = schema.get("enum").and_then(Value::as_array) {
        if !enum_vals.iter().any(|candidate| candidate == value) {
            errors.push(format!("{path}: value not in schema enum"));
        }
    }
    if let Some(obj) = value.as_object() {
        if let Some(req) = schema.get("required").and_then(Value::as_array) {
            for key in req.iter().filter_map(Value::as_str) {
                if !obj.contains_key(key) {
                    errors.push(format!("{path}: missing required key '{key}'"));
                }
            }
        }
        let props = schema.get("properties").and_then(Value::as_object);
        let forbid_additional =
            schema.get("additionalProperties").and_then(Value::as_bool) == Some(false);
        for (k, v) in obj {
            if let Some(prop_schema) = props.and_then(|p| p.get(k)) {
                validate_node(&format!("{path}.{k}"), v, prop_schema, errors);
            } else if forbid_additional {
                errors.push(format!("{path}: unexpected additional property '{k}'"));
            }
        }
    }
    if let Some(arr) = value.as_array() {
        if let Some(item_schema) = schema.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                validate_node(&format!("{path}[{idx}]"), item, item_schema, errors);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{contains_ignore_case, validate_json_against_schema};
    use serde_json::json;

    #[test]
    fn validate_json_against_schema_checks_types_and_required() {
        let schema = json!({
            "type": "object",
            "required": ["ok", "items"],
            "properties": {
                "ok": { "type": "boolean" },
                "items": { "type": "array", "items": { "type": "string" } }
            },
            "additionalProperties": false
        });
        assert!(
            validate_json_against_schema(&json!({"ok": true, "items": ["a"]}), &schema).is_ok()
        );
        assert!(validate_json_against_schema(&json!({"ok": "yes", "items": []}), &schema).is_err());
        assert!(validate_json_against_schema(&json!({"ok": true}), &schema).is_err());
        assert!(validate_json_against_schema(
            &json!({"ok": true, "items": [], "extra": 1}),
            &schema
        )
        .is_err());
    }

    #[test]
    fn clean_session_title_compacts_windows_and_unix_paths_while_keeping_normal_titles() {
        assert_eq!(
            super::clean_session_title_text(
                r#"C:\Users\27852\Desktop\xigu-fa-交接\_scripts\pull_issues2.py 帮我查重"#,
                48
            ),
            "xigu-fa-交接/pull_issues2.py 帮我查重"
        );
        assert_eq!(
            super::clean_session_title_text(r#"C:\Users\27852\Desktop\xi..."#, 48),
            "xi..."
        );
        assert_eq!(
            super::clean_session_title_text("Implement SQLite readonly preview panel", 48),
            "Implement SQLite readonly preview panel"
        );
        assert_eq!(
            super::clean_session_title_text("请只回复一个字好g", 48),
            "请只回复一个字好"
        );
        assert_eq!(
            super::clean_session_title_text("支持 Ctrl+K 搜索和 UI优化", 48),
            "支持 Ctrl+K 搜索和 UI优化"
        );
    }

    #[test]
    fn contains_ignore_case_handles_ascii_empty_and_unicode() {
        assert!(contains_ignore_case("HelloWorld", ""));
        assert!(contains_ignore_case("HelloWorld", "lowo"));
        assert!(!contains_ignore_case("Hi", "longer"));
        assert!(!contains_ignore_case("HelloWorld", "xyz"));
        assert!(contains_ignore_case("项目总结 Report", "总结 r"));
    }
}
