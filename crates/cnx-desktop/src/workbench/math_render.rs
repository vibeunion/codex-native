//! Pure-Rust + Pure-GPUI Native LaTeX Math Renderer (Zero WebView).
//!
//! Parity with Codex Desktop `26.1110` / `26.1111` & CLI `0.173.0`:
//! - Renders display (`$$...$$`, `\[...\]`) and inline (`$...$`, `\(...\)`) math directly in GPUI
//! - Strict currency disambiguation: `$19.99`, `$200 to $500`, `$1,200.00/mo`, `$PATH` stay plain prose
//! - Native GPUI stacked flex `\frac{num}{den}`, `\sqrt{...}`, 2D `\begin{pmatrix|bmatrix|cases}...\end{...}`,
//!   `\underbrace{...}_{...}` / `\overbrace{...}^{...}`, combining math accents (`\hat`, `\bar`, `\vec`, `\tilde`, `\dot`),
//!   Unicode superscripts/subscripts, Greek letters, operators, and 1-click LaTeX source copy.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProseOrMathChunk {
    Prose(String),
    DisplayMath { raw: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MatrixBracketKind {
    Plain,
    Paren,
    Bracket,
    Brace,
    Pipe,
    Cases,
}

impl MatrixBracketKind {
    fn from_env(env: &str) -> Option<Self> {
        Some(match env {
            "matrix" | "array" | "aligned" | "align" => Self::Plain,
            "pmatrix" => Self::Paren,
            "bmatrix" => Self::Bracket,
            "Bmatrix" => Self::Brace,
            "vmatrix" | "Vmatrix" => Self::Pipe,
            "cases" => Self::Cases,
            _ => return None,
        })
    }

    fn delimiters(self) -> (&'static str, &'static str) {
        match self {
            Self::Plain => ("", ""),
            Self::Paren => ("(", ")"),
            Self::Bracket => ("[", "]"),
            Self::Brace => ("{", "}"),
            Self::Pipe => ("|", "|"),
            Self::Cases => ("{", ""),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MathNode {
    Text(String),
    Frac {
        num: Vec<MathNode>,
        den: Vec<MathNode>,
    },
    Sqrt(Vec<MathNode>),
    BraceAnnot {
        over: bool,
        body: Vec<MathNode>,
        label: Vec<MathNode>,
    },
    Matrix {
        kind: MatrixBracketKind,
        rows: Vec<Vec<Vec<MathNode>>>,
    },
}

/// Returns `true` when an inline `$...$` span is actually a mathematical formula rather than
/// currency (`$19.99`, `$200`, `$1,000`) or shell variables (`$HOME`).
pub(crate) fn is_genuine_inline_math(inner: &str, char_after_closing: Option<char>) -> bool {
    let trimmed = inner.trim();
    if trimmed.is_empty() || inner.starts_with(' ') || inner.ends_with(' ') || inner.contains('\n')
    {
        return false;
    }
    if char_after_closing.is_some_and(|c| c.is_ascii_digit() || c.is_ascii_alphabetic()) {
        return false;
    }
    let first = trimmed.chars().next().unwrap_or(' ');
    if first.is_ascii_digit()
        && !trimmed.contains('\\')
        && !trimmed.contains('^')
        && !trimmed.contains('_')
        && !trimmed.contains('=')
        && !trimmed.contains('+')
        && !trimmed.contains('*')
    {
        let currency_like = trimmed.chars().all(|c| {
            c.is_ascii_digit()
                || matches!(c, '.' | ',' | '/' | '%' | 'k' | 'K' | 'm' | 'M' | 'b' | 'B')
        });
        if currency_like {
            return false;
        }
    }
    trimmed.contains('\\')
        || trimmed.contains('^')
        || trimmed.contains('_')
        || trimmed.contains('=')
        || trimmed.contains('+')
        || trimmed.contains('<')
        || trimmed.contains('>')
        || (trimmed.len() == 1 && first.is_ascii_alphabetic())
        || (trimmed.contains('(') && trimmed.contains(')'))
}

pub(crate) fn split_prose_and_math(prose: &str) -> Vec<ProseOrMathChunk> {
    let mut chunks = Vec::new();
    let mut current_prose = String::with_capacity(prose.len());
    let bytes = prose.as_bytes();
    let mut i = 0usize;
    let mut in_inline_code = false;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_inline_code = !in_inline_code;
            current_prose.push('`');
            i += 1;
            continue;
        }
        if !in_inline_code {
            if i + 1 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'$' {
                if let Some(rel_end) = prose[i + 2..].find("$$") {
                    let inner = prose[i + 2..i + 2 + rel_end].trim();
                    if !inner.is_empty() {
                        if !current_prose.trim().is_empty() {
                            chunks
                                .push(ProseOrMathChunk::Prose(std::mem::take(&mut current_prose)));
                        } else {
                            current_prose.clear();
                        }
                        chunks.push(ProseOrMathChunk::DisplayMath {
                            raw: inner.to_string(),
                        });
                        i += 2 + rel_end + 2;
                        continue;
                    }
                }
            }
            if i + 1 < bytes.len() && bytes[i] == b'\\' && bytes[i + 1] == b'[' {
                if let Some(rel_end) = prose[i + 2..].find("\\]") {
                    let inner = prose[i + 2..i + 2 + rel_end].trim();
                    if !inner.is_empty() {
                        if !current_prose.trim().is_empty() {
                            chunks
                                .push(ProseOrMathChunk::Prose(std::mem::take(&mut current_prose)));
                        } else {
                            current_prose.clear();
                        }
                        chunks.push(ProseOrMathChunk::DisplayMath {
                            raw: inner.to_string(),
                        });
                        i += 2 + rel_end + 2;
                        continue;
                    }
                }
            }
            if i + 1 < bytes.len() && bytes[i] == b'\\' && bytes[i + 1] == b'(' {
                if let Some(rel_end) = prose[i + 2..].find("\\)") {
                    let inner = prose[i + 2..i + 2 + rel_end].trim();
                    if !inner.is_empty() && !inner.contains('\n') {
                        current_prose.push_str(&format_inline_latex_to_unicode(inner));
                        i += 2 + rel_end + 2;
                        continue;
                    }
                }
            }
            if bytes[i] == b'$' && (i == 0 || bytes[i - 1] != b'\\') {
                if let Some(rel_end) = find_closing_single_dollar(&prose[i + 1..]) {
                    let inner = &prose[i + 1..i + 1 + rel_end];
                    let after_close = prose[i + 1 + rel_end + 1..].chars().next();
                    if is_genuine_inline_math(inner, after_close) {
                        current_prose.push_str(&format_inline_latex_to_unicode(inner));
                        i += 1 + rel_end + 1;
                        continue;
                    }
                }
            }
        }
        let ch = prose[i..].chars().next().unwrap_or(' ');
        current_prose.push(ch);
        i += ch.len_utf8();
    }

    if !current_prose.is_empty() {
        chunks.push(ProseOrMathChunk::Prose(current_prose));
    }
    chunks
}

fn find_closing_single_dollar(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut j = 0usize;
    while j < bytes.len() {
        if bytes[j] == b'\n' || bytes[j] == b'`' {
            return None;
        }
        if bytes[j] == b'$' && (j == 0 || bytes[j - 1] != b'\\') {
            if j + 1 < bytes.len() && bytes[j + 1] == b'$' {
                return None;
            }
            return Some(j);
        }
        j += 1;
    }
    None
}

fn combining_accent_for_cmd(cmd: &str) -> Option<char> {
    Some(match cmd {
        "hat" | "widehat" => '\u{0302}',
        "bar" | "overline" => '\u{0304}',
        "vec" | "overrightarrow" => '\u{20D7}',
        "tilde" | "widetilde" => '\u{0303}',
        "dot" => '\u{0307}',
        "ddot" => '\u{0308}',
        _ => return None,
    })
}

fn latex_cmd_to_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "Gamma" => "Γ",
        "delta" => "δ",
        "Delta" => "Δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" | "vartheta" => "θ",
        "Theta" => "Θ",
        "kappa" => "κ",
        "lambda" => "λ",
        "Lambda" => "Λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "Xi" => "Ξ",
        "pi" => "π",
        "Pi" => "Π",
        "rho" => "ρ",
        "sigma" => "σ",
        "Sigma" => "Σ",
        "tau" => "τ",
        "phi" | "varphi" => "φ",
        "Phi" => "Φ",
        "chi" => "χ",
        "psi" => "ψ",
        "Psi" => "Ψ",
        "omega" => "ω",
        "Omega" => "Ω",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "oint" => "∮",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "neq" | "ne" => "≠",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "propto" => "∝",
        "in" => "∈",
        "notin" => "∉",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "cup" => "∪",
        "cap" => "∩",
        "forall" => "∀",
        "exists" => "∃",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "Rightarrow" => "⇒",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "ldots" | "dots" => "…",
        "cdots" => "⋯",
        "quad" => "  ",
        "qquad" => "    ",
        "," | ";" | " " => " ",
        "left" | "right" => "",
        _ => return None,
    })
}

fn to_superscript_char(c: char) -> Option<char> {
    Some(match c {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        '+' => '⁺',
        '-' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'n' => 'ⁿ',
        'i' => 'ⁱ',
        'T' => 'ᵀ',
        _ => return None,
    })
}

fn to_subscript_char(c: char) -> Option<char> {
    Some(match c {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        '+' => '₊',
        '-' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'i' => 'ᵢ',
        'j' => 'ⱼ',
        'k' => 'ₖ',
        'm' => 'ₘ',
        'n' => 'ₙ',
        'o' => 'ₒ',
        'p' => 'ₚ',
        'r' => 'ᵣ',
        's' => 'ₛ',
        't' => 'ₜ',
        'u' => 'ᵤ',
        'v' => 'ᵥ',
        'x' => 'ₓ',
        _ => return None,
    })
}

fn read_braced_group(s: &str) -> Option<(&str, usize)> {
    let trimmed = s.trim_start();
    let ws = s.len() - trimmed.len();
    if !trimmed.starts_with('{') {
        return None;
    }
    let mut depth = 0usize;
    for (idx, ch) in trimmed.char_indices() {
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some((&trimmed[1..idx], ws + idx + 1));
            }
        }
    }
    None
}

pub(crate) fn format_inline_latex_to_unicode(src: &str) -> String {
    let nodes = parse_math_nodes(src);
    flatten_nodes_to_unicode(&nodes)
}

fn flatten_nodes_to_unicode(nodes: &[MathNode]) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            MathNode::Text(t) => out.push_str(t),
            MathNode::Frac { num, den } => {
                let n = flatten_nodes_to_unicode(num);
                let d = flatten_nodes_to_unicode(den);
                if n.chars().count() <= 2 && d.chars().count() <= 2 {
                    out.push_str(&format!("{n}⁄{d}"));
                } else {
                    out.push_str(&format!("({n})/({d})"));
                }
            }
            MathNode::Sqrt(inner) => {
                let b = flatten_nodes_to_unicode(inner);
                if b.chars().count() <= 2 {
                    out.push_str(&format!("√{b}"));
                } else {
                    out.push_str(&format!("√({b})"));
                }
            }
            MathNode::BraceAnnot { body, label, .. } => {
                let b = flatten_nodes_to_unicode(body);
                let l = flatten_nodes_to_unicode(label);
                if l.is_empty() {
                    out.push_str(&b);
                } else {
                    out.push_str(&format!("{b} [{l}]"));
                }
            }
            MathNode::Matrix { kind, rows } => {
                let (l, r) = kind.delimiters();
                let rendered_rows: Vec<String> = rows
                    .iter()
                    .map(|cols| {
                        cols.iter()
                            .map(|cell| flatten_nodes_to_unicode(cell))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .collect();
                out.push_str(&format!("{l}{}{r}", rendered_rows.join("; ")));
            }
        }
    }
    out
}

fn parse_matrix_body(raw_body: &str) -> Vec<Vec<Vec<MathNode>>> {
    let mut rows = Vec::new();
    for row_str in raw_body.split("\\\\") {
        let trimmed_row = row_str.trim();
        if trimmed_row.is_empty() {
            continue;
        }
        let cols: Vec<Vec<MathNode>> = trimmed_row
            .split('&')
            .map(|cell| parse_math_nodes(cell.trim()))
            .collect();
        rows.push(cols);
    }
    rows
}

pub(crate) fn parse_math_nodes(src: &str) -> Vec<MathNode> {
    let mut nodes = Vec::new();
    let mut cur = String::new();
    let mut i = 0usize;

    while i < src.len() {
        let rest = &src[i..];
        if let Some(after_bs) = rest.strip_prefix('\\') {
            let cmd: String = after_bs
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            if cmd == "begin" {
                let after_cmd = &after_bs[cmd.len()..];
                if let Some((env_name, c1)) = read_braced_group(after_cmd) {
                    let end_tag = format!("\\end{{{env_name}}}");
                    let body_slice = &after_cmd[c1..];
                    if let Some(end_pos) = body_slice.find(&end_tag) {
                        if let Some(kind) = MatrixBracketKind::from_env(env_name.trim()) {
                            if !cur.is_empty() {
                                nodes.push(MathNode::Text(std::mem::take(&mut cur)));
                            }
                            let mut inner_body = &body_slice[..end_pos];
                            // Strip optional column alignment `{cc}` on `\begin{array}{cc}`
                            if env_name.trim() == "array" {
                                if let Some((_, align_len)) = read_braced_group(inner_body) {
                                    inner_body = &inner_body[align_len..];
                                }
                            }
                            nodes.push(MathNode::Matrix {
                                kind,
                                rows: parse_matrix_body(inner_body),
                            });
                            i += 1 + cmd.len() + c1 + end_pos + end_tag.len();
                            continue;
                        }
                    }
                }
            } else if cmd == "frac" || cmd == "dfrac" || cmd == "tfrac" {
                let after_cmd = &after_bs[cmd.len()..];
                if let Some((num_s, c1)) = read_braced_group(after_cmd) {
                    if let Some((den_s, c2)) = read_braced_group(&after_cmd[c1..]) {
                        if !cur.is_empty() {
                            nodes.push(MathNode::Text(std::mem::take(&mut cur)));
                        }
                        nodes.push(MathNode::Frac {
                            num: parse_math_nodes(num_s),
                            den: parse_math_nodes(den_s),
                        });
                        i += 1 + cmd.len() + c1 + c2;
                        continue;
                    }
                }
            } else if cmd == "underbrace" || cmd == "overbrace" {
                let over = cmd == "overbrace";
                let after_cmd = &after_bs[cmd.len()..];
                if let Some((body_s, c1)) = read_braced_group(after_cmd) {
                    let tail = after_cmd[c1..].trim_start();
                    let ws = after_cmd[c1..].len() - tail.len();
                    let expected_op = if over { '^' } else { '_' };
                    let (label_nodes, extra) = if tail.starts_with(expected_op) {
                        if let Some((lbl_s, c2)) = read_braced_group(&tail[1..]) {
                            (parse_math_nodes(lbl_s), ws + 1 + c2)
                        } else {
                            (Vec::new(), 0)
                        }
                    } else {
                        (Vec::new(), 0)
                    };
                    if !cur.is_empty() {
                        nodes.push(MathNode::Text(std::mem::take(&mut cur)));
                    }
                    nodes.push(MathNode::BraceAnnot {
                        over,
                        body: parse_math_nodes(body_s),
                        label: label_nodes,
                    });
                    i += 1 + cmd.len() + c1 + extra;
                    continue;
                }
            } else if cmd == "sqrt" {
                let after_cmd = &after_bs[cmd.len()..];
                if let Some((inner_s, c1)) = read_braced_group(after_cmd) {
                    if !cur.is_empty() {
                        nodes.push(MathNode::Text(std::mem::take(&mut cur)));
                    }
                    nodes.push(MathNode::Sqrt(parse_math_nodes(inner_s)));
                    i += 1 + cmd.len() + c1;
                    continue;
                }
            } else if let Some(comb) = combining_accent_for_cmd(&cmd) {
                let after_cmd = &after_bs[cmd.len()..];
                if let Some((inner_s, c1)) = read_braced_group(after_cmd) {
                    let evaluated = format_inline_latex_to_unicode(inner_s);
                    let mut chars = evaluated.chars();
                    if let Some(first_ch) = chars.next() {
                        cur.push(first_ch);
                        cur.push(comb);
                        for rem in chars {
                            cur.push(rem);
                        }
                    }
                    i += 1 + cmd.len() + c1;
                    continue;
                }
            } else if matches!(
                cmd.as_str(),
                "text" | "mathrm" | "mathbf" | "mathit" | "mathcal" | "operatorname"
            ) {
                let after_cmd = &after_bs[cmd.len()..];
                if let Some((inner_s, c1)) = read_braced_group(after_cmd) {
                    cur.push_str(&format_inline_latex_to_unicode(inner_s));
                    i += 1 + cmd.len() + c1;
                    continue;
                }
            } else if !cmd.is_empty() {
                if let Some(sym) = latex_cmd_to_symbol(&cmd) {
                    cur.push_str(sym);
                } else {
                    cur.push_str(&cmd);
                }
                i += 1 + cmd.len();
                if src[i..].starts_with(' ') {
                    i += 1;
                }
                continue;
            } else if let Some(esc) = after_bs.chars().next() {
                if let Some(sym) = latex_cmd_to_symbol(&esc.to_string()) {
                    cur.push_str(sym);
                } else {
                    cur.push(esc);
                }
                i += 1 + esc.len_utf8();
                continue;
            }
        }

        if rest.starts_with('^') || rest.starts_with('_') {
            let is_sup = rest.starts_with('^');
            let after_op = &rest[1..];
            let (raw_grp, consumed) = if let Some((g, c)) = read_braced_group(after_op) {
                (g.to_string(), 1 + c)
            } else if let Some(ch) = after_op.chars().next() {
                (ch.to_string(), 1 + ch.len_utf8())
            } else {
                (String::new(), 1)
            };
            let evaluated = format_inline_latex_to_unicode(&raw_grp);
            let mapped: Option<String> = evaluated
                .chars()
                .map(|c| {
                    if is_sup {
                        to_superscript_char(c)
                    } else {
                        to_subscript_char(c)
                    }
                })
                .collect();
            if let Some(uni) = mapped.filter(|s| !s.is_empty()) {
                cur.push_str(&uni);
            } else {
                cur.push(if is_sup { '^' } else { '_' });
                if evaluated.chars().count() > 1 {
                    cur.push('(');
                    cur.push_str(&evaluated);
                    cur.push(')');
                } else {
                    cur.push_str(&evaluated);
                }
            }
            i += consumed;
            continue;
        }

        let ch = rest.chars().next().unwrap_or(' ');
        if ch != '{' && ch != '}' {
            cur.push(ch);
        }
        i += ch.len_utf8();
    }

    if !cur.is_empty() {
        nodes.push(MathNode::Text(cur));
    }
    nodes
}

fn render_math_nodes_gpui(nodes: &[MathNode], font_size: f32, colors: &ThemeColors) -> AnyElement {
    let mut row = div().h_flex().items_center().flex_wrap().gap(px(3.));
    for node in nodes {
        match node {
            MathNode::Text(t) => {
                row = row.child(
                    div()
                        .text_size(px(font_size))
                        .text_color(rgb(colors.text_primary))
                        .child(t.clone()),
                );
            }
            MathNode::Frac { num, den } => {
                let child_sz = (font_size * 0.88).max(11.0);
                row = row.child(
                    div()
                        .v_flex()
                        .items_center()
                        .px(px(4.))
                        .child(render_math_nodes_gpui(num, child_sz, colors))
                        .child(
                            div()
                                .w_full()
                                .h(px(1.))
                                .my(px(1.5))
                                .bg(rgb(colors.text_primary)),
                        )
                        .child(render_math_nodes_gpui(den, child_sz, colors)),
                );
            }
            MathNode::Sqrt(inner) => {
                row = row.child(
                    div()
                        .h_flex()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(font_size * 1.1))
                                .text_color(rgb(colors.text_primary))
                                .child("√"),
                        )
                        .child(
                            div()
                                .border_t_1()
                                .border_color(rgb(colors.text_primary))
                                .pt(px(1.))
                                .px(px(2.))
                                .child(render_math_nodes_gpui(inner, font_size * 0.95, colors)),
                        ),
                );
            }
            MathNode::BraceAnnot { over, body, label } => {
                let lbl_sz = (font_size * 0.78).max(10.0);
                let mut col = div().v_flex().items_center().px(px(3.));
                if *over {
                    if !label.is_empty() {
                        col = col.child(render_math_nodes_gpui(label, lbl_sz, colors));
                    }
                    col = col
                        .child(div().w_full().h(px(1.)).bg(rgba(colors.foreground_subtle)))
                        .child(render_math_nodes_gpui(body, font_size, colors));
                } else {
                    col = col
                        .child(render_math_nodes_gpui(body, font_size, colors))
                        .child(div().w_full().h(px(1.)).bg(rgba(colors.foreground_subtle)));
                    if !label.is_empty() {
                        col = col.child(render_math_nodes_gpui(label, lbl_sz, colors));
                    }
                }
                row = row.child(col);
            }
            MathNode::Matrix { kind, rows } => {
                let (left_delim, right_delim) = kind.delimiters();
                let cell_sz = (font_size * 0.92).max(11.0);
                let grid = div().v_flex().gap(px(3.)).children(rows.iter().map(|cols| {
                    div().h_flex().items_center().gap(px(10.)).children(
                        cols.iter()
                            .map(|cell| render_math_nodes_gpui(cell, cell_sz, colors)),
                    )
                }));
                let mut wrap = div().h_flex().items_center().gap(px(4.)).px(px(3.));
                if !left_delim.is_empty() {
                    wrap = wrap.child(
                        div()
                            .text_size(px(font_size * 1.35))
                            .text_color(rgb(colors.text_primary))
                            .child(left_delim),
                    );
                }
                wrap = wrap.child(grid);
                if !right_delim.is_empty() {
                    wrap = wrap.child(
                        div()
                            .text_size(px(font_size * 1.35))
                            .text_color(rgb(colors.text_primary))
                            .child(right_delim),
                    );
                }
                row = row.child(wrap);
            }
        }
    }
    row.into_any_element()
}

impl PiDesktopApp {
    pub(super) fn render_display_math_block(
        &self,
        elem_id: String,
        raw_latex: &str,
        font_size: f32,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let nodes = parse_math_nodes(raw_latex);
        let copy_src = format!("$$\n{}\n$$", raw_latex.trim());
        div()
            .id(SharedString::from(elem_id.clone()))
            .my_1p5()
            .w_full()
            .px_4()
            .py_2p5()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(colors.card_border))
            .bg(rgba(colors.card_user_bg))
            .h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .id(SharedString::from(format!("{elem_id}-inner")))
                    .flex_1()
                    .h_flex()
                    .justify_center()
                    .overflow_x_scroll()
                    .child(render_math_nodes_gpui(&nodes, font_size + 1.5, colors)),
            )
            .child(
                Button::new(SharedString::from(format!("{elem_id}-copy")))
                    .ghost()
                    .xsmall()
                    .tooltip(self.tr("复制 LaTeX 源码", "Copy LaTeX"))
                    .child("TeX")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_src.clone()));
                        this.status_message =
                            this.tr("已复制 LaTeX 公式", "Copied LaTeX formula").into();
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        format_inline_latex_to_unicode, parse_math_nodes, split_prose_and_math, MathNode,
        MatrixBracketKind, ProseOrMathChunk,
    };

    #[core::prelude::v1::test]
    fn currency_values_are_never_misclassified_as_inline_math() {
        let prose = "Plans range from $19.99 to $200/mo, saving $1,250 per year while $x^2 + y^2 = r^2$ holds.";
        let chunks = split_prose_and_math(prose);
        assert_eq!(chunks.len(), 1);
        match &chunks[0] {
            ProseOrMathChunk::Prose(out) => {
                assert!(out.contains("$19.99 to $200/mo"));
                assert!(out.contains("$1,250"));
                assert!(out.contains("x² + y² = r²"));
            }
            _ => panic!("expected single prose chunk"),
        }
    }

    #[core::prelude::v1::test]
    fn display_math_and_frac_parse_into_structured_gpui_nodes() {
        let text = "Intro:\n$$\\frac{\\alpha + \\beta}{\\sqrt{n_0}} = \\infty$$\nDone.";
        let chunks = split_prose_and_math(text);
        assert_eq!(chunks.len(), 3);
        match &chunks[1] {
            ProseOrMathChunk::DisplayMath { raw } => {
                let nodes = parse_math_nodes(raw);
                assert!(matches!(nodes.first(), Some(MathNode::Frac { .. })));
            }
            _ => panic!("expected DisplayMath"),
        }
    }

    #[core::prelude::v1::test]
    fn matrix_underbrace_and_combining_accents_parse_cleanly() {
        let nodes = parse_math_nodes(
            "\\begin{bmatrix} 1 & \\hat{x} \\\\ 0 & \\bar{y} \\end{bmatrix} + \\underbrace{a + b}_{k}",
        );
        assert!(matches!(
            nodes.first(),
            Some(MathNode::Matrix {
                kind: MatrixBracketKind::Bracket,
                rows
            }) if rows.len() == 2 && rows[0].len() == 2
        ));
        assert!(nodes
            .iter()
            .any(|n| matches!(n, MathNode::BraceAnnot { over: false, .. })));
        let acc = format_inline_latex_to_unicode("\\hat{x} + \\vec{v}");
        assert!(acc.contains("x\u{0302}"));
        assert!(acc.contains("v\u{20D7}"));
    }
}
