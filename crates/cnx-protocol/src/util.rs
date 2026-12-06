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
    fn contains_ignore_case_handles_ascii_empty_and_unicode() {
        assert!(contains_ignore_case("HelloWorld", ""));
        assert!(contains_ignore_case("HelloWorld", "lowo"));
        assert!(!contains_ignore_case("Hi", "longer"));
        assert!(!contains_ignore_case("HelloWorld", "xyz"));
        assert!(contains_ignore_case("项目总结 Report", "总结 r"));
    }
}
