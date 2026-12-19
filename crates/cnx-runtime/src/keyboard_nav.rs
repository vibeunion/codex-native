//! Slash-command argument autocomplete and Vim-style count prefix parsing.

/// Completes the trailing argument token of a slash command using matching candidates.
pub fn complete_slash_command_arg(input: &str, candidates: &[&str]) -> Vec<String> {
    let trimmed = input.trim_start();
    if !trimmed.starts_with('/') {
        return Vec::new();
    }
    let Some((cmd, rest)) = trimmed.split_once(char::is_whitespace) else {
        return Vec::new();
    };
    let prefix = rest.trim_start().to_ascii_lowercase();
    candidates
        .iter()
        .filter(|cand| cand.to_ascii_lowercase().starts_with(&prefix))
        .map(|cand| format!("{cmd} {cand}"))
        .collect()
}

/// Parses an optional numeric count prefix from a Vim-style motion sequence (e.g. `"3w"` -> `(3, "w")`).
pub fn parse_vim_motion_prefix(sequence: &str) -> Option<(usize, &str)> {
    let trimmed = sequence.trim();
    if trimmed.is_empty() {
        return None;
    }
    let digit_end = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if digit_end == trimmed.len() {
        return None;
    }
    let count = if digit_end == 0 {
        1
    } else {
        trimmed[..digit_end].parse::<usize>().ok()?.max(1)
    };
    let motion = &trimmed[digit_end..];
    if motion.is_empty() {
        None
    } else {
        Some((count, motion))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_slash_command_arguments() {
        let matches =
            complete_slash_command_arg("/mcp lo", &["login", "logout", "list", "status"]);
        assert_eq!(matches, vec!["/mcp login", "/mcp logout"]);
        assert!(complete_slash_command_arg("plain text", &["login"]).is_empty());
    }

    #[test]
    fn parses_vim_count_prefixes() {
        assert_eq!(parse_vim_motion_prefix("3w"), Some((3, "w")));
        assert_eq!(parse_vim_motion_prefix("2dd"), Some((2, "dd")));
        assert_eq!(parse_vim_motion_prefix("G"), Some((1, "G")));
        assert_eq!(parse_vim_motion_prefix("12"), None);
    }
}
