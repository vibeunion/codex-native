pub fn sanitize_scheme(value: &str) -> String {
    let cleaned: String = value
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '+' | '.' | '-')
        })
        .collect();
    if cleaned.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
        cleaned
    } else {
        "agentconfig".to_string()
    }
}

pub fn default_scheme(slug: &str, configured: &str) -> String {
    let scheme = sanitize_scheme(configured);
    if scheme == "agentconfig" && slug != "codex-native" {
        slug.replace('-', "")
    } else {
        scheme
    }
}
