//! Declarative `{{variable}}` prompt template extraction and validation.

use std::collections::{BTreeSet, HashMap};

/// Extracts unique `{{var_name}}` placeholder names in sorted order.
pub fn extract_template_vars(template: &str) -> Vec<String> {
    let mut vars = BTreeSet::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after_start = &rest[start + 2..];
        let Some(end) = after_start.find("}}") else {
            break;
        };
        let key = after_start[..end].trim();
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            vars.insert(key.to_string());
        }
        rest = &after_start[end + 2..];
    }
    vars.into_iter().collect()
}

/// Renders a prompt template, returning missing variable names if any required slot is blank.
pub fn render_prompt_template(
    template: &str,
    values: &HashMap<String, String>,
) -> Result<String, Vec<String>> {
    let required = extract_template_vars(template);
    let missing: Vec<String> = required
        .iter()
        .filter(|k| values.get(*k).map(|v| v.trim().is_empty()).unwrap_or(true))
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    let mut rendered = template.to_string();
    for key in required {
        let val = values[&key].trim();
        rendered = rendered.replace(&format!("{{{{{key}}}}}"), val);
    }
    Ok(rendered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_renders_template_variables() {
        let tpl = "Check {{service}} release notes for {{version}} and summarize risks.";
        assert_eq!(
            extract_template_vars(tpl),
            vec!["service".to_string(), "version".to_string()]
        );

        let mut vals = HashMap::new();
        vals.insert("service".into(), "gateway".into());
        assert_eq!(
            render_prompt_template(tpl, &vals),
            Err(vec!["version".to_string()])
        );

        vals.insert("version".into(), "v1.8.0".into());
        assert_eq!(
            render_prompt_template(tpl, &vals).unwrap(),
            "Check gateway release notes for v1.8.0 and summarize risks."
        );
    }
}
