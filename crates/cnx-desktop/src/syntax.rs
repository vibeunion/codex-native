fn language_keywords(ext: &str) -> &'static [&'static str] {
    if ext.eq_ignore_ascii_case("rs") {
        &[
            "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "for", "while", "loop",
            "if", "else", "match", "return", "use", "mod", "crate", "super", "self", "Self",
            "async", "await", "move", "where", "const", "static", "type", "true", "false",
        ]
    } else if ext.eq_ignore_ascii_case("ts")
        || ext.eq_ignore_ascii_case("tsx")
        || ext.eq_ignore_ascii_case("js")
        || ext.eq_ignore_ascii_case("jsx")
    {
        &[
            "function",
            "const",
            "let",
            "var",
            "return",
            "if",
            "else",
            "for",
            "while",
            "switch",
            "case",
            "import",
            "export",
            "from",
            "type",
            "interface",
            "class",
            "extends",
            "async",
            "await",
            "new",
            "try",
            "catch",
            "throw",
            "true",
            "false",
            "null",
            "undefined",
        ]
    } else if ext.eq_ignore_ascii_case("py") {
        &[
            "def", "class", "return", "if", "elif", "else", "for", "while", "import", "from", "as",
            "with", "try", "except", "finally", "raise", "async", "await", "True", "False", "None",
            "lambda", "yield", "pass",
        ]
    } else if ext.eq_ignore_ascii_case("go") {
        &[
            "func",
            "package",
            "import",
            "var",
            "const",
            "type",
            "struct",
            "interface",
            "return",
            "if",
            "else",
            "for",
            "range",
            "switch",
            "case",
            "go",
            "defer",
            "chan",
            "select",
            "true",
            "false",
            "nil",
        ]
    } else if ext.eq_ignore_ascii_case("sh")
        || ext.eq_ignore_ascii_case("bash")
        || ext.eq_ignore_ascii_case("zsh")
    {
        &[
            "if", "then", "else", "elif", "fi", "for", "do", "done", "case", "esac", "in",
            "function", "local", "export", "return", "exit", "true", "false",
        ]
    } else if ext.eq_ignore_ascii_case("sql") {
        &[
            "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
            "JOIN", "LEFT", "INNER", "ON", "GROUP", "BY", "ORDER", "LIMIT", "CREATE", "TABLE",
            "select", "from", "where", "insert", "update", "delete", "join", "order", "limit",
        ]
    } else {
        &["true", "false", "null", "return", "if", "else", "fn"]
    }
}

fn is_hash_comment_ext(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("py")
        || ext.eq_ignore_ascii_case("sh")
        || ext.eq_ignore_ascii_case("bash")
        || ext.eq_ignore_ascii_case("zsh")
        || ext.eq_ignore_ascii_case("toml")
        || ext.eq_ignore_ascii_case("yaml")
        || ext.eq_ignore_ascii_case("yml")
}

fn scan_code_line_ranges(
    file_path: &str,
    line: &str,
    dark: bool,
    mut on_span: impl FnMut(std::ops::Range<usize>, Option<u32>),
) {
    let ext = file_path.rsplit('.').next().unwrap_or("");
    let keywords = language_keywords(ext);
    let hash_comments = is_hash_comment_ext(ext);

    let c_comment = if dark { 0x6b7280 } else { 0x64748b };
    let c_string = if dark { 0xa3e635 } else { 0x15803d };
    let c_keyword = if dark { 0xc084fc } else { 0x7e22ce };
    let c_number = if dark { 0xfbbf24 } else { 0xb45309 };

    let bytes = line.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        // Multi-byte UTF-8 spans are always non-delimiter plain text (unless inside a comment/string above).
        if b >= 0x80 {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] >= 0x80 {
                j += 1;
            }
            on_span(i..j, None);
            i = j;
            continue;
        }

        // Line comments
        let is_slash_comment = b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/';
        let is_hash_comment = b == b'#' && hash_comments;
        if is_slash_comment || is_hash_comment {
            on_span(i..line.len(), Some(c_comment));
            break;
        }

        // Strings and Rust lifetimes/char literals
        if b == b'\'' && ext.eq_ignore_ascii_case("rs") {
            let after_tick = &line[i + 1..];
            if after_tick.starts_with('\\') {
                // Escaped char literal such as '\n', '\'', '\x7f', '\u{1f600}'
                let mut j = i + 2;
                if j < bytes.len() && bytes[j] == b'\'' {
                    j += 1;
                }
                while j < bytes.len() && j < i + 14 {
                    if bytes[j] == b'\'' {
                        j += 1;
                        on_span(i..j, Some(c_string));
                        i = j;
                        break;
                    }
                    if bytes[j].is_ascii_whitespace() {
                        break;
                    }
                    j += 1;
                }
                if i == j {
                    continue;
                }
            } else if let Some(ch) = after_tick.chars().next() {
                let next_idx = i + 1 + ch.len_utf8();
                if ch != '\'' && bytes.get(next_idx) == Some(&b'\'') {
                    on_span(i..next_idx + 1, Some(c_string));
                    i = next_idx + 1;
                    continue;
                }
            }
            // Otherwise treat `'name` / `'_` as a Rust lifetime or loop label rather than an unclosed string.
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > i + 1 {
                on_span(i..j, Some(c_keyword));
            } else {
                on_span(i..i + 1, None);
            }
            i = j;
            continue;
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            let mut j = i + 1;
            let mut escaped = false;
            while j < bytes.len() {
                let bj = bytes[j];
                if bj >= 0x80 {
                    escaped = false;
                    j += 1;
                    continue;
                }
                if escaped {
                    escaped = false;
                } else if bj == b'\\' {
                    escaped = true;
                } else if bj == quote {
                    j += 1;
                    break;
                }
                j += 1;
            }
            on_span(i..j, Some(c_string));
            i = j;
            continue;
        }

        // Numbers
        if b.is_ascii_digit()
            && (i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
        {
            let mut j = i + 1;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'.' || bytes[j] == b'_')
            {
                j += 1;
            }
            on_span(i..j, Some(c_number));
            i = j;
            continue;
        }

        // Identifiers / Keywords
        if b.is_ascii_alphabetic() || b == b'_' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let word = &line[i..j];
            let col = if keywords.contains(&word) {
                Some(c_keyword)
            } else {
                None
            };
            on_span(i..j, col);
            i = j;
            continue;
        }

        // Contiguous plain ASCII punctuation/whitespace run
        let mut j = i + 1;
        while j < bytes.len() {
            let bj = bytes[j];
            if bj >= 0x80
                || bj == b'"'
                || bj == b'\''
                || bj.is_ascii_alphanumeric()
                || bj == b'_'
                || (bj == b'/' && j + 1 < bytes.len() && bytes[j + 1] == b'/')
                || (bj == b'#' && hash_comments)
            {
                break;
            }
            j += 1;
        }
        on_span(i..j, None);
        i = j;
    }
}

pub fn highlight_code_line_ranges(
    file_path: &str,
    line: &str,
    dark: bool,
) -> Vec<(std::ops::Range<usize>, u32)> {
    let mut out: Vec<(std::ops::Range<usize>, u32)> = Vec::new();
    scan_code_line_ranges(file_path, line, dark, |range, col| {
        let Some(color) = col else {
            return;
        };
        if range.start >= range.end {
            return;
        }
        if let Some((last_range, last_col)) = out.last_mut() {
            if *last_col == color && last_range.end == range.start {
                last_range.end = range.end;
                return;
            }
        }
        out.push((range, color));
    });
    out
}

#[cfg(test)]
pub fn highlight_code_line(file_path: &str, line: &str, dark: bool) -> Vec<(String, Option<u32>)> {
    let mut out: Vec<(String, Option<u32>)> = Vec::new();
    scan_code_line_ranges(file_path, line, dark, |range, col| {
        let seg = &line[range];
        if seg.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last.1 == col {
                last.0.push_str(seg);
                return;
            }
        }
        out.push((seg.to_owned(), col));
    });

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

    #[test]
    fn highlights_python_hash_comments_escaped_strings_and_utf8() {
        let line = "msg = \"hi \\\"世界\\\"\" # 中文注释 123";
        let spans = highlight_code_line("SCRIPT.PY", line, false);
        let reconstructed: String = spans.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(reconstructed, line);
        assert!(spans
            .iter()
            .any(|(t, c)| t == "\"hi \\\"世界\\\"\"" && c.is_some()));
        assert!(spans
            .iter()
            .any(|(t, c)| t == "# 中文注释 123" && c.is_some()));
    }

    #[test]
    fn handles_json_utf8_and_numbers_near_identifiers() {
        let line = r#"{"a1": 3.14, "标题": true} // tail"#;
        let spans = highlight_code_line("data.json", line, true);
        let reconstructed: String = spans.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(reconstructed, line);
        assert!(spans.iter().any(|(t, c)| t == "3.14" && c.is_some()));
        assert!(spans.iter().any(|(t, c)| t == "true" && c.is_some()));
        assert!(spans.iter().any(|(t, c)| t == "// tail" && c.is_some()));
        // `1` inside `a1` must not be highlighted as a number
        assert!(!spans.iter().any(|(t, c)| t == "1" && c.is_some()));

        for (path, sample, d) in [
            ("src/main.rs", "let x = 42; // \"note\"", true),
            (
                "SCRIPT.PY",
                "msg = \"hi \\\"世界\\\"\" # 中文注释 123",
                false,
            ),
            ("data.json", line, true),
        ] {
            let expected: Vec<(&str, u32)> = highlight_code_line(path, sample, d)
                .into_iter()
                .filter_map(|(s, c)| c.map(|col| (Box::leak(s.into_boxed_str()) as &str, col)))
                .collect();
            let ranges: Vec<(&str, u32)> = highlight_code_line_ranges(path, sample, d)
                .into_iter()
                .map(|(r, col)| (&sample[r], col))
                .collect();
            assert_eq!(ranges, expected);
        }
    }

    #[test]
    fn rust_lifetimes_do_not_highlight_as_unclosed_strings() {
        let line = "fn foo<'a, 'static>(x: &'a str) -> char { '\\n' }";
        let spans = highlight_code_line("src/lib.rs", line, true);
        let reconstructed: String = spans.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(reconstructed, line);
        assert!(spans.iter().any(|(t, c)| t == "'a" && c.is_some()));
        assert!(spans.iter().any(|(t, c)| t.contains("str") && c.is_none()));
        assert!(spans.iter().any(|(t, c)| t == "'\\n'" && c.is_some()));
    }
}
