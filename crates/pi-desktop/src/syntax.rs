fn language_keywords(ext: &str) -> &'static [&'static str] {
    match ext {
        "rs" => &[
            "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "for", "while", "loop",
            "if", "else", "match", "return", "use", "mod", "crate", "super", "self", "Self",
            "async", "await", "move", "where", "const", "static", "type", "true", "false",
        ],
        "ts" | "tsx" | "js" | "jsx" => &[
            "function", "const", "let", "var", "return", "if", "else", "for", "while", "switch",
            "case", "import", "export", "from", "type", "interface", "class", "extends", "async",
            "await", "new", "try", "catch", "throw", "true", "false", "null", "undefined",
        ],
        "py" => &[
            "def", "class", "return", "if", "elif", "else", "for", "while", "import", "from",
            "as", "with", "try", "except", "finally", "raise", "async", "await", "True", "False",
            "None", "lambda", "yield", "pass",
        ],
        "go" => &[
            "func", "package", "import", "var", "const", "type", "struct", "interface", "return",
            "if", "else", "for", "range", "switch", "case", "go", "defer", "chan", "select",
            "true", "false", "nil",
        ],
        "sh" | "bash" | "zsh" => &[
            "if", "then", "else", "elif", "fi", "for", "do", "done", "case", "esac", "in",
            "function", "local", "export", "return", "exit", "true", "false",
        ],
        "sql" => &[
            "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
            "JOIN", "LEFT", "INNER", "ON", "GROUP", "BY", "ORDER", "LIMIT", "CREATE", "TABLE",
            "select", "from", "where", "insert", "update", "delete", "join", "order", "limit",
        ],
        _ => &["true", "false", "null", "return", "if", "else", "fn"],
    }
}

pub fn highlight_code_line(file_path: &str, line: &str, dark: bool) -> Vec<(String, Option<u32>)> {
    let ext = file_path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let keywords = language_keywords(&ext);

    let c_comment = if dark { 0x6b7280 } else { 0x64748b };
    let c_string = if dark { 0xa3e635 } else { 0x15803d };
    let c_keyword = if dark { 0xc084fc } else { 0x7e22ce };
    let c_number = if dark { 0xfbbf24 } else { 0xb45309 };

    let mut out: Vec<(String, Option<u32>)> = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0usize;

    let push_span = |out: &mut Vec<(String, Option<u32>)>, s: String, col: Option<u32>| {
        if s.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last.1 == col {
                last.0.push_str(&s);
                return;
            }
        }
        out.push((s, col));
    };

    while i < chars.len() {
        let ch = chars[i];
        // Line comments
        let is_slash_comment = ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/';
        let is_hash_comment = ch == '#'
            && matches!(ext.as_str(), "py" | "sh" | "bash" | "zsh" | "toml" | "yaml" | "yml");
        if is_slash_comment || is_hash_comment {
            let rest: String = chars[i..].iter().collect();
            push_span(&mut out, rest, Some(c_comment));
            break;
        }

        // Strings
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let mut j = i + 1;
            let mut escaped = false;
            while j < chars.len() {
                if escaped {
                    escaped = false;
                } else if chars[j] == '\\' {
                    escaped = true;
                } else if chars[j] == quote {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            push_span(&mut out, s, Some(c_string));
            i = j;
            continue;
        }

        // Numbers
        if ch.is_ascii_digit()
            && (i == 0 || (!chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_'))
        {
            let mut j = i;
            while j < chars.len()
                && (chars[j].is_ascii_alphanumeric() || chars[j] == '.' || chars[j] == '_')
            {
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            push_span(&mut out, s, Some(c_number));
            i = j;
            continue;
        }

        // Identifiers / Keywords
        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut j = i;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            let col = if keywords.contains(&word.as_str()) {
                Some(c_keyword)
            } else {
                None
            };
            push_span(&mut out, word, col);
            i = j;
            continue;
        }

        push_span(&mut out, ch.to_string(), None);
        i += 1;
    }

    if out.is_empty() {
        out.push((String::new(), None));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_keywords_strings_numbers_and_comments() {
        let spans = highlight_code_line("src/main.rs", "let x = 42; // \"note\"", true);
        assert_eq!(spans[0].0, "let");
        assert!(spans[0].1.is_some());
        assert!(spans.iter().any(|(t, c)| t == "42" && c.is_some()));
        assert!(spans
            .iter()
            .any(|(t, c)| t.contains("// \"note\"") && c.is_some()));
    }
}
