fn language_keywords(ext: &str) -> &'static [&'static str] {
    let lower = ext.to_ascii_lowercase();
    match lower.as_str() {
        "rs" => &[
            "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "for", "while", "loop",
            "if", "else", "match", "return", "use", "mod", "crate", "super", "self", "Self",
            "async", "await", "move", "where", "const", "static", "type", "true", "false", "ref",
            "dyn", "unsafe", "extern", "macro", "union",
        ],
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => &[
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
            "default",
            "break",
            "continue",
            "import",
            "export",
            "from",
            "type",
            "interface",
            "class",
            "extends",
            "implements",
            "private",
            "public",
            "protected",
            "readonly",
            "static",
            "enum",
            "namespace",
            "declare",
            "async",
            "await",
            "new",
            "try",
            "catch",
            "finally",
            "throw",
            "typeof",
            "instanceof",
            "in",
            "of",
            "delete",
            "void",
            "yield",
            "super",
            "this",
            "true",
            "false",
            "null",
            "undefined",
        ],
        "py" | "pyi" | "pyw" => &[
            "def", "class", "return", "if", "elif", "else", "for", "while", "import", "from", "as",
            "with", "try", "except", "finally", "raise", "async", "await", "True", "False", "None",
            "lambda", "yield", "pass", "and", "or", "not", "in", "is", "global", "nonlocal",
            "assert", "del", "break", "continue", "match",
        ],
        "go" => &[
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
            "default",
            "go",
            "defer",
            "chan",
            "select",
            "break",
            "continue",
            "fallthrough",
            "goto",
            "map",
            "true",
            "false",
            "nil",
        ],
        "sh" | "bash" | "zsh" | "fish" => &[
            "if", "then", "else", "elif", "fi", "for", "do", "done", "case", "esac", "in",
            "function", "local", "export", "return", "exit", "true", "false", "while", "until",
            "select", "time", "alias", "unset", "shift", "source", "eval", "exec", "trap", "set",
            "break", "continue",
        ],
        "sql" => &[
            "SELECT",
            "FROM",
            "WHERE",
            "INSERT",
            "INTO",
            "VALUES",
            "UPDATE",
            "SET",
            "DELETE",
            "JOIN",
            "LEFT",
            "RIGHT",
            "INNER",
            "OUTER",
            "FULL",
            "ON",
            "GROUP",
            "BY",
            "ORDER",
            "LIMIT",
            "OFFSET",
            "CREATE",
            "TABLE",
            "ALTER",
            "DROP",
            "INDEX",
            "VIEW",
            "PRIMARY",
            "KEY",
            "FOREIGN",
            "REFERENCES",
            "DISTINCT",
            "HAVING",
            "UNION",
            "ALL",
            "AS",
            "AND",
            "OR",
            "NOT",
            "NULL",
            "IS",
            "IN",
            "LIKE",
            "BETWEEN",
            "CASE",
            "WHEN",
            "THEN",
            "ELSE",
            "END",
            "WITH",
            "RETURNING",
            "BEGIN",
            "COMMIT",
            "ROLLBACK",
        ],
        "json" | "jsonc" => &["true", "false", "null"],
        "toml" => &["true", "false", "inf", "nan"],
        "yaml" | "yml" => &["true", "false", "null", "yes", "no", "on", "off"],
        "c" | "h" => &[
            "auto", "break", "case", "const", "continue", "default", "do", "else", "enum",
            "extern", "for", "goto", "if", "inline", "register", "restrict", "return", "sizeof",
            "static", "struct", "switch", "typedef", "union", "volatile", "while", "NULL", "true",
            "false",
        ],
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => &[
            "auto",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "constexpr",
            "continue",
            "default",
            "delete",
            "do",
            "else",
            "enum",
            "explicit",
            "extern",
            "false",
            "for",
            "friend",
            "goto",
            "if",
            "inline",
            "mutable",
            "namespace",
            "new",
            "noexcept",
            "nullptr",
            "operator",
            "override",
            "private",
            "protected",
            "public",
            "return",
            "sizeof",
            "static",
            "struct",
            "switch",
            "template",
            "this",
            "throw",
            "true",
            "try",
            "typedef",
            "typename",
            "union",
            "using",
            "virtual",
            "volatile",
            "while",
        ],
        "java" => &[
            "abstract",
            "assert",
            "boolean",
            "break",
            "byte",
            "case",
            "catch",
            "char",
            "class",
            "const",
            "continue",
            "default",
            "do",
            "double",
            "else",
            "enum",
            "extends",
            "final",
            "finally",
            "float",
            "for",
            "if",
            "implements",
            "import",
            "instanceof",
            "int",
            "interface",
            "long",
            "native",
            "new",
            "package",
            "private",
            "protected",
            "public",
            "return",
            "short",
            "static",
            "super",
            "switch",
            "synchronized",
            "this",
            "throw",
            "throws",
            "try",
            "void",
            "volatile",
            "while",
            "true",
            "false",
            "null",
        ],
        "kt" | "kts" => &[
            "abstract",
            "class",
            "companion",
            "const",
            "data",
            "do",
            "else",
            "enum",
            "false",
            "final",
            "for",
            "fun",
            "if",
            "import",
            "in",
            "interface",
            "internal",
            "is",
            "null",
            "object",
            "open",
            "override",
            "package",
            "private",
            "protected",
            "public",
            "return",
            "sealed",
            "super",
            "suspend",
            "this",
            "throw",
            "true",
            "try",
            "val",
            "var",
            "when",
            "while",
        ],
        "cs" => &[
            "abstract",
            "as",
            "async",
            "await",
            "base",
            "bool",
            "break",
            "byte",
            "case",
            "catch",
            "char",
            "class",
            "const",
            "continue",
            "decimal",
            "default",
            "delegate",
            "do",
            "double",
            "else",
            "enum",
            "event",
            "explicit",
            "extern",
            "false",
            "finally",
            "fixed",
            "float",
            "for",
            "foreach",
            "if",
            "implicit",
            "in",
            "int",
            "interface",
            "internal",
            "is",
            "lock",
            "long",
            "namespace",
            "new",
            "null",
            "object",
            "operator",
            "out",
            "override",
            "params",
            "private",
            "protected",
            "public",
            "readonly",
            "ref",
            "return",
            "sealed",
            "short",
            "sizeof",
            "static",
            "string",
            "struct",
            "switch",
            "this",
            "throw",
            "true",
            "try",
            "typeof",
            "using",
            "var",
            "virtual",
            "void",
            "while",
        ],
        "rb" => &[
            "alias", "and", "begin", "break", "case", "class", "def", "defined?", "do", "else",
            "elsif", "end", "ensure", "false", "for", "if", "in", "module", "next", "nil", "not",
            "or", "redo", "require", "rescue", "retry", "return", "self", "super", "then", "true",
            "undef", "unless", "until", "when", "while", "yield",
        ],
        "php" => &[
            "abstract",
            "and",
            "array",
            "as",
            "break",
            "callable",
            "case",
            "catch",
            "class",
            "clone",
            "const",
            "continue",
            "declare",
            "default",
            "do",
            "echo",
            "else",
            "elseif",
            "empty",
            "enddeclare",
            "endfor",
            "endforeach",
            "endif",
            "endswitch",
            "endwhile",
            "enum",
            "extends",
            "false",
            "final",
            "finally",
            "fn",
            "for",
            "foreach",
            "function",
            "global",
            "if",
            "implements",
            "include",
            "instanceof",
            "interface",
            "isset",
            "namespace",
            "new",
            "null",
            "or",
            "print",
            "private",
            "protected",
            "public",
            "require",
            "return",
            "static",
            "switch",
            "throw",
            "trait",
            "true",
            "try",
            "unset",
            "use",
            "var",
            "while",
            "yield",
        ],
        "lua" => &[
            "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto",
            "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until",
            "while",
        ],
        "css" | "scss" | "less" => &[
            "media",
            "import",
            "keyframes",
            "font-face",
            "supports",
            "layer",
            "container",
            "charset",
            "namespace",
            "page",
            "from",
            "to",
            "and",
            "not",
            "only",
            "screen",
            "important",
        ],
        "html" | "htm" | "xhtml" | "xml" | "svg" | "vue" | "svelte" => &[],
        _ => &["true", "false", "null", "return", "if", "else", "fn"],
    }
}

#[derive(Clone, Copy, Default)]
struct SyntaxFlags {
    slash_comments: bool,
    block_comments: bool,
    hash_comments: bool,
    sql_dash_comments: bool,
    sql_case_insensitive_keywords: bool,
    c_preprocessor: bool,
    css_property_keys: bool,
    css_hash_colors: bool,
    markup: bool,
}

fn syntax_flags(ext: &str) -> SyntaxFlags {
    let lower = ext.to_ascii_lowercase();
    let e = lower.as_str();
    let c_family = matches!(e, "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx");
    let css = matches!(e, "css" | "scss" | "less");
    let markup = matches!(
        e,
        "html" | "htm" | "xhtml" | "xml" | "svg" | "vue" | "svelte"
    );
    let slash_comments = c_family
        || css
        || matches!(
            e,
            "rs" | "ts"
                | "tsx"
                | "mts"
                | "cts"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "go"
                | "java"
                | "kt"
                | "kts"
                | "cs"
                | "php"
                | "swift"
                | "dart"
                | "json"
                | "jsonc"
                | "zig"
        );
    let hash_comments = matches!(
        e,
        "py" | "pyi"
            | "pyw"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "toml"
            | "yaml"
            | "yml"
            | "rb"
            | "php"
            | "pl"
            | "ps1"
            | "ini"
            | "cfg"
            | "conf"
            | "properties"
            | "env"
            | "dockerfile"
            | "makefile"
            | "mk"
    );
    SyntaxFlags {
        slash_comments,
        block_comments: slash_comments || css,
        hash_comments,
        sql_dash_comments: e == "sql",
        sql_case_insensitive_keywords: e == "sql",
        c_preprocessor: c_family,
        css_property_keys: css,
        css_hash_colors: css,
        markup,
    }
}

fn css_property_follows(bytes: &[u8], mut j: usize) -> bool {
    while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
        j += 1;
    }
    if j + 1 >= bytes.len() || bytes[j] != b':' || bytes[j + 1] == b':' {
        return false;
    }
    // Require a space after `:` so selectors like `a:hover` are not treated as properties.
    bytes[j + 1] == b' ' || bytes[j + 1] == b'\t'
}

fn scan_markup_line_ranges(
    line: &str,
    dark: bool,
    mut on_span: impl FnMut(std::ops::Range<usize>, Option<u32>),
) {
    let c_comment = if dark { 0x6b7280 } else { 0x64748b };
    let c_string = if dark { 0xa3e635 } else { 0x15803d };
    let c_keyword = if dark { 0xc084fc } else { 0x7e22ce };
    let c_number = if dark { 0xfbbf24 } else { 0xb45309 };

    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if line[i..].starts_with("<!--") {
            let end = line[i + 4..]
                .find("-->")
                .map(|r| i + 4 + r + 3)
                .unwrap_or(line.len());
            on_span(i..end, Some(c_comment));
            i = end;
            continue;
        }
        let b = bytes[i];
        if b == b'<' {
            let mut name_start = i + 1;
            if name_start < bytes.len() && matches!(bytes[name_start], b'/' | b'!' | b'?') {
                name_start += 1;
            }
            let mut j = name_start;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric()
                    || matches!(bytes[j], b'_' | b'-' | b':' | b'.'))
            {
                j += 1;
            }
            if j > name_start {
                on_span(i..name_start, None);
                on_span(name_start..j, Some(c_keyword));
                i = j;
            } else {
                on_span(i..i + 1, None);
                i += 1;
            }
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
        if b >= 0x80 {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] >= 0x80 {
                j += 1;
            }
            on_span(i..j, None);
            i = j;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let mut j = i + 1;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric()
                    || matches!(bytes[j], b'_' | b'-' | b':' | b'.'))
            {
                j += 1;
            }
            let in_tag = line[..i]
                .rfind('<')
                .is_some_and(|lt| line[lt..i].rfind('>').is_none());
            on_span(i..j, in_tag.then_some(c_keyword));
            i = j;
            continue;
        }
        if b.is_ascii_digit() {
            let mut j = i + 1;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'.' | b'%'))
            {
                j += 1;
            }
            on_span(i..j, Some(c_number));
            i = j;
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() {
            let bj = bytes[j];
            if bj >= 0x80
                || matches!(bj, b'<' | b'"' | b'\'')
                || bj.is_ascii_alphanumeric()
                || bj == b'_'
            {
                break;
            }
            j += 1;
        }
        on_span(i..j, None);
        i = j;
    }
}

fn scan_code_line_ranges(
    file_path: &str,
    line: &str,
    dark: bool,
    mut on_span: impl FnMut(std::ops::Range<usize>, Option<u32>),
) {
    let file_name = file_path
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(file_path);
    let ext = if file_name.eq_ignore_ascii_case("dockerfile") {
        "dockerfile"
    } else if file_name.eq_ignore_ascii_case("makefile") {
        "makefile"
    } else {
        file_path.rsplit('.').next().unwrap_or("")
    };
    let flags = syntax_flags(ext);
    if flags.markup {
        scan_markup_line_ranges(line, dark, on_span);
        return;
    }
    let keywords = language_keywords(ext);

    let c_comment = if dark { 0x6b7280 } else { 0x64748b };
    let c_string = if dark { 0xa3e635 } else { 0x15803d };
    let c_keyword = if dark { 0xc084fc } else { 0x7e22ce };
    let c_number = if dark { 0xfbbf24 } else { 0xb45309 };
    let preprocessor_offset = if flags.c_preprocessor {
        let leading = line.len() - line.trim_start().len();
        line[leading..].starts_with('#').then_some(leading)
    } else {
        None
    };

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

        // C/C++ preprocessor directives such as `#include` / `#define`.
        if preprocessor_offset == Some(i) && b == b'#' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            on_span(i..j, Some(c_keyword));
            i = j;
            continue;
        }

        // Block comments `/* ... */` (single-line span or rest of line).
        if flags.block_comments && b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let end = line[i + 2..]
                .find("*/")
                .map(|r| i + 2 + r + 2)
                .unwrap_or(line.len());
            on_span(i..end, Some(c_comment));
            if end >= line.len() {
                break;
            }
            i = end;
            continue;
        }

        // Line comments
        let is_slash_comment =
            flags.slash_comments && b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/';
        let is_sql_dash_comment =
            flags.sql_dash_comments && b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-';
        let hash_boundary = i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b';';
        let is_hash_comment = flags.hash_comments && b == b'#' && hash_boundary;
        if is_slash_comment || is_sql_dash_comment || is_hash_comment {
            on_span(i..line.len(), Some(c_comment));
            break;
        }

        // CSS hex colors `#ff00aa` are values, not comments.
        if flags.css_hash_colors && b == b'#' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j > i + 1 && j - (i + 1) <= 8 {
                on_span(i..j, Some(c_number));
                i = j;
                continue;
            }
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
            let is_keyword = if flags.sql_case_insensitive_keywords {
                keywords.iter().any(|k| k.eq_ignore_ascii_case(word))
            } else {
                keywords.contains(&word)
            };
            let col = if is_keyword || (flags.css_property_keys && css_property_follows(bytes, j)) {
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
            let hash_boundary =
                j == 0 || bytes[j - 1].is_ascii_whitespace() || bytes[j - 1] == b';';
            if bj >= 0x80
                || bj == b'"'
                || bj == b'\''
                || bj.is_ascii_alphanumeric()
                || bj == b'_'
                || (flags.slash_comments
                    && bj == b'/'
                    && j + 1 < bytes.len()
                    && bytes[j + 1] == b'/')
                || (flags.block_comments
                    && bj == b'/'
                    && j + 1 < bytes.len()
                    && bytes[j + 1] == b'*')
                || (flags.sql_dash_comments
                    && bj == b'-'
                    && j + 1 < bytes.len()
                    && bytes[j + 1] == b'-')
                || (flags.hash_comments && bj == b'#' && hash_boundary)
                || (flags.css_hash_colors && bj == b'#')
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

    #[test]
    fn highlights_extended_language_coverage() {
        // C/C++ preprocessor directive, string and block comment.
        let cpp = highlight_code_line("src/main.cpp", "#include <vector> /* note */", true);
        let reconstructed: String = cpp.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(reconstructed, "#include <vector> /* note */");
        assert!(cpp.iter().any(|(t, c)| t == "#include" && c.is_some()));
        assert!(cpp
            .iter()
            .any(|(t, c)| t.contains("/* note */") && c.is_some()));

        // HTML comments, tag names, attributes and quoted values.
        let html = highlight_code_line(
            "index.html",
            r#"<!-- note --> <div class="x">hi</div>"#,
            true,
        );
        assert!(html
            .iter()
            .any(|(t, c)| t.contains("<!-- note -->") && c.is_some()));
        assert!(html.iter().any(|(t, c)| t == "div" && c.is_some()));
        assert!(html.iter().any(|(t, c)| t == "class" && c.is_some()));
        assert!(html.iter().any(|(t, c)| t == "\"x\"" && c.is_some()));
        assert!(html.iter().any(|(t, c)| t.contains("hi") && c.is_none()));

        // CSS properties, block comments and hex colors (not hash comments).
        let css = highlight_code_line("a.css", "/* c */ color: #ff00aa;", true);
        assert!(css
            .iter()
            .any(|(t, c)| t.contains("/* c */") && c.is_some()));
        assert!(css.iter().any(|(t, c)| t == "color" && c.is_some()));
        assert!(css.iter().any(|(t, c)| t == "#ff00aa" && c.is_some()));

        // SQL `--` comments and case-insensitive keywords.
        let sql = highlight_code_line("q.sql", "select 1 -- note", false);
        assert!(sql.iter().any(|(t, c)| t == "select" && c.is_some()));
        assert!(sql
            .iter()
            .any(|(t, c)| t.contains("-- note") && c.is_some()));

        // YAML/TOML hash comments and boolean keywords.
        let yaml = highlight_code_line("config.yml", "enabled: true # note", true);
        assert!(yaml.iter().any(|(t, c)| t == "true" && c.is_some()));
        assert!(yaml
            .iter()
            .any(|(t, c)| t.contains("# note") && c.is_some()));
        let toml = highlight_code_line("Cargo.toml", "debug = false # note", true);
        assert!(toml.iter().any(|(t, c)| t == "false" && c.is_some()));

        // Java, C# and Kotlin keywords.
        for (path, sample, kw) in [
            ("Main.java", "public class Main {}", "public"),
            ("Program.cs", "using System; class P {}", "using"),
            ("Main.kt", "fun main() { val x = 1 }", "fun"),
        ] {
            let spans = highlight_code_line(path, sample, true);
            assert!(spans.iter().any(|(t, c)| t == kw && c.is_some()));
            let joined: String = spans.iter().map(|(s, _)| s.as_str()).collect();
            assert_eq!(joined, sample);
        }
    }
}
