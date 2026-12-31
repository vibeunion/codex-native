//! Pure-Rust POSIX/GNU `sed` fallback builtin for `brush_shell` on Windows and minimal hosts.

use brush_core::builtins::{
    Builtin, ContentOptions, ContentType, Invocation, ParseArgs, UsageError,
};
use brush_core::extensions::ShellExtensions;
use brush_core::{ExecutionContext, ExecutionExitCode, ExecutionResult};
use regex::{Captures, Regex, RegexBuilder};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

pub(crate) struct SedBuiltin {
    quiet: bool,
    extended_regex: bool,
    show_version: bool,
    show_help: bool,
    in_place_suffix: Option<String>,
    scripts: Vec<String>,
    script_files: Vec<String>,
    positional: Vec<String>,
}

impl ParseArgs for SedBuiltin {
    fn content(
        name: &str,
        _content_type: ContentType,
        _options: &ContentOptions,
    ) -> Result<String, brush_core::Error> {
        Ok(format!(
            "{name} [-nEr] [-i[SUFFIX]] [-e SCRIPT]... [-f FILE]... [SCRIPT] [FILE...]\n"
        ))
    }

    fn parse(invocation: Invocation<'_>) -> Result<Self, UsageError> {
        let mut quiet = false;
        let mut extended_regex = false;
        let mut show_version = false;
        let mut show_help = false;
        let mut in_place_suffix: Option<String> = None;
        let mut scripts = Vec::new();
        let mut script_files = Vec::new();
        let mut positional = Vec::new();
        let mut after_dd = false;

        let args: Vec<String> = invocation.args().iter().map(|a| a.to_string()).collect();
        let mut idx = 0usize;
        while idx < args.len() {
            let arg = &args[idx];
            if !after_dd && arg == "--" {
                after_dd = true;
                idx += 1;
                continue;
            }
            if !after_dd && arg.starts_with("--") {
                if matches!(arg.as_str(), "--quiet" | "--silent") {
                    quiet = true;
                } else if arg == "--version" {
                    show_version = true;
                } else if arg == "--help" {
                    show_help = true;
                } else if arg == "--regexp-extended" {
                    extended_regex = true;
                } else if arg == "--in-place" {
                    in_place_suffix = Some(String::new());
                } else if let Some(sfx) = arg.strip_prefix("--in-place=") {
                    in_place_suffix = Some(sfx.to_string());
                } else if let Some(scr) = arg.strip_prefix("--expression=") {
                    scripts.push(scr.to_string());
                } else if arg == "--expression" {
                    idx += 1;
                    let Some(scr) = args.get(idx) else {
                        return Err(UsageError::new(format!(
                            "{}: option '--expression' requires an argument",
                            invocation.name()
                        )));
                    };
                    scripts.push(scr.clone());
                } else if let Some(sf) = arg.strip_prefix("--file=") {
                    script_files.push(sf.to_string());
                } else if arg == "--file" {
                    idx += 1;
                    let Some(sf) = args.get(idx) else {
                        return Err(UsageError::new(format!(
                            "{}: option '--file' requires an argument",
                            invocation.name()
                        )));
                    };
                    script_files.push(sf.clone());
                } else {
                    return Err(UsageError::new(format!(
                        "{}: unrecognized option '{arg}'",
                        invocation.name()
                    )));
                }
                idx += 1;
                continue;
            }
            if !after_dd && arg.starts_with('-') && arg.len() > 1 {
                let chars: Vec<char> = arg[1..].chars().collect();
                let mut c_idx = 0usize;
                while c_idx < chars.len() {
                    match chars[c_idx] {
                        'n' => quiet = true,
                        'V' => show_version = true,
                        'E' | 'r' => extended_regex = true,
                        'u' => {}
                        'e' => {
                            if c_idx + 1 < chars.len() {
                                let rest: String = chars[c_idx + 1..].iter().collect();
                                scripts.push(rest);
                            } else {
                                idx += 1;
                                let Some(scr) = args.get(idx) else {
                                    return Err(UsageError::new(format!(
                                        "{}: option requires an argument -- 'e'",
                                        invocation.name()
                                    )));
                                };
                                scripts.push(scr.clone());
                            }
                            break;
                        }
                        'f' => {
                            if c_idx + 1 < chars.len() {
                                let rest: String = chars[c_idx + 1..].iter().collect();
                                script_files.push(rest);
                            } else {
                                idx += 1;
                                let Some(sf) = args.get(idx) else {
                                    return Err(UsageError::new(format!(
                                        "{}: option requires an argument -- 'f'",
                                        invocation.name()
                                    )));
                                };
                                script_files.push(sf.clone());
                            }
                            break;
                        }
                        'i' => {
                            if c_idx + 1 < chars.len() {
                                let rest: String = chars[c_idx + 1..].iter().collect();
                                in_place_suffix = Some(rest);
                            } else if args.get(idx + 1).is_some_and(|next| next.is_empty())
                                && args.get(idx + 2).is_some()
                            {
                                // Handle macOS/BSD style `sed -i '' 's/a/b/' file` gracefully too.
                                in_place_suffix = Some(String::new());
                                idx += 1;
                            } else {
                                in_place_suffix = Some(String::new());
                            }
                            break;
                        }
                        other => {
                            return Err(UsageError::new(format!(
                                "{}: invalid option -- '{other}'",
                                invocation.name()
                            )));
                        }
                    }
                    c_idx += 1;
                }
                idx += 1;
                continue;
            }
            positional.push(arg.clone());
            idx += 1;
        }

        Ok(Self {
            quiet,
            extended_regex,
            show_version,
            show_help,
            in_place_suffix,
            scripts,
            script_files,
            positional,
        })
    }
}

#[derive(Clone)]
enum SedAddr {
    Line(usize),
    Last,
    Regex(Regex),
}

#[derive(Clone)]
enum SedRange {
    All,
    Single(SedAddr),
    Span(SedAddr, SedAddr),
}

#[derive(Clone, Copy)]
enum SubOccurrence {
    First,
    Global,
    Nth(usize),
}

#[derive(Clone)]
enum SedOp {
    Substitute {
        regex: Regex,
        replacement: String,
        occurrence: SubOccurrence,
        print_on_match: bool,
    },
    Delete,
    Print,
    Quit,
    Append(String),
    Insert(String),
    Change(String),
    Transliterate(Vec<char>, Vec<char>),
}

#[derive(Clone)]
struct SedCmd {
    range: SedRange,
    negated: bool,
    op: SedOp,
}

fn bre_to_ere(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut i = 0usize;
    let mut in_class = false;
    while i < chars.len() {
        let c = chars[i];
        if in_class {
            out.push(c);
            if c == ']' && !(i > 0 && chars[i - 1] == '[') {
                in_class = false;
            }
            i += 1;
            continue;
        }
        if c == '[' {
            in_class = true;
            out.push(c);
            i += 1;
            continue;
        }
        if c == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match next {
                '(' | ')' | '{' | '}' | '+' | '?' | '|' => {
                    out.push(next);
                }
                _ => {
                    out.push('\\');
                    out.push(next);
                }
            }
            i += 2;
            continue;
        }
        if matches!(c, '(' | ')' | '{' | '}' | '+' | '?' | '|') {
            out.push('\\');
            out.push(c);
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn compile_sed_regex(pat: &str, extended: bool, case_insensitive: bool) -> Result<Regex, String> {
    let expr = if extended {
        pat.to_string()
    } else {
        bre_to_ere(pat)
    };
    RegexBuilder::new(&expr)
        .case_insensitive(case_insensitive)
        .build()
        .map_err(|e| format!("invalid regex '{pat}': {e}"))
}

fn parse_delimited(chars: &[char], mut idx: usize, delim: char) -> Result<(String, usize), String> {
    let mut buf = String::new();
    while idx < chars.len() {
        let ch = chars[idx];
        if ch == '\\' && idx + 1 < chars.len() {
            let next = chars[idx + 1];
            if next == delim {
                buf.push(delim);
            } else {
                buf.push('\\');
                buf.push(next);
            }
            idx += 2;
            continue;
        }
        if ch == delim {
            return Ok((buf, idx + 1));
        }
        buf.push(ch);
        idx += 1;
    }
    Err(format!("unterminated '{delim}' expression"))
}

fn parse_addr(
    chars: &[char],
    mut idx: usize,
    extended: bool,
) -> Result<(Option<SedAddr>, usize), String> {
    while idx < chars.len() && matches!(chars[idx], ' ' | '\t') {
        idx += 1;
    }
    if idx >= chars.len() {
        return Ok((None, idx));
    }
    if chars[idx] == '$' {
        return Ok((Some(SedAddr::Last), idx + 1));
    }
    if chars[idx].is_ascii_digit() {
        let start = idx;
        while idx < chars.len() && chars[idx].is_ascii_digit() {
            idx += 1;
        }
        let s: String = chars[start..idx].iter().collect();
        let n: usize = s
            .parse()
            .map_err(|_| format!("invalid line number '{s}'"))?;
        return Ok((Some(SedAddr::Line(n)), idx));
    }
    if chars[idx] == '/' {
        let (pat, next_idx) = parse_delimited(chars, idx + 1, '/')?;
        let re = compile_sed_regex(&pat, extended, false)?;
        return Ok((Some(SedAddr::Regex(re)), next_idx));
    }
    Ok((None, idx))
}

fn parse_sed_program(source: &str, extended: bool) -> Result<Vec<SedCmd>, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut idx = 0usize;
    let mut cmds = Vec::new();
    let mut last_sub_regex: Option<String> = None;

    while idx < chars.len() {
        while idx < chars.len() && matches!(chars[idx], ' ' | '\t' | ';' | '\r' | '\n') {
            idx += 1;
        }
        if idx >= chars.len() {
            break;
        }
        if chars[idx] == '#' {
            while idx < chars.len() && chars[idx] != '\n' {
                idx += 1;
            }
            continue;
        }

        let (a1, next1) = parse_addr(&chars, idx, extended)?;
        idx = next1;
        while idx < chars.len() && matches!(chars[idx], ' ' | '\t') {
            idx += 1;
        }
        let range = if let Some(first) = a1 {
            if idx < chars.len() && chars[idx] == ',' {
                let (a2_opt, next2) = parse_addr(&chars, idx + 1, extended)?;
                let Some(second) = a2_opt else {
                    return Err("expected second address after ','".into());
                };
                idx = next2;
                SedRange::Span(first, second)
            } else {
                SedRange::Single(first)
            }
        } else {
            SedRange::All
        };

        while idx < chars.len() && matches!(chars[idx], ' ' | '\t') {
            idx += 1;
        }
        let mut negated = false;
        if idx < chars.len() && chars[idx] == '!' {
            negated = true;
            idx += 1;
            while idx < chars.len() && matches!(chars[idx], ' ' | '\t') {
                idx += 1;
            }
        }
        if idx >= chars.len() {
            return Err("unexpected end of sed script".into());
        }

        let op_ch = chars[idx];
        idx += 1;
        let op = match op_ch {
            'd' => SedOp::Delete,
            'p' => SedOp::Print,
            'q' => SedOp::Quit,
            's' => {
                if idx >= chars.len() {
                    return Err("unterminated 's' command".into());
                }
                let delim = chars[idx];
                let (raw_pat, after_pat) = parse_delimited(&chars, idx + 1, delim)?;
                let (replacement, after_repl) = parse_delimited(&chars, after_pat, delim)?;
                idx = after_repl;
                let effective_pat = if raw_pat.is_empty() {
                    last_sub_regex
                        .clone()
                        .ok_or_else(|| "no previous regular expression".to_string())?
                } else {
                    last_sub_regex = Some(raw_pat.clone());
                    raw_pat
                };
                let mut occurrence = SubOccurrence::First;
                let mut case_insensitive = false;
                let mut print_on_match = false;
                while idx < chars.len() && !matches!(chars[idx], ';' | '\n' | '\r') {
                    match chars[idx] {
                        'g' => occurrence = SubOccurrence::Global,
                        'i' | 'I' => case_insensitive = true,
                        'p' => print_on_match = true,
                        '1'..='9' => {
                            let start = idx;
                            while idx + 1 < chars.len() && chars[idx + 1].is_ascii_digit() {
                                idx += 1;
                            }
                            let num_str: String = chars[start..=idx].iter().collect();
                            if let Ok(n) = num_str.parse::<usize>() {
                                occurrence = SubOccurrence::Nth(n);
                            }
                        }
                        ' ' | '\t' => {}
                        flag => return Err(format!("unsupported 's' flag '{flag}'")),
                    }
                    idx += 1;
                }
                let regex = compile_sed_regex(&effective_pat, extended, case_insensitive)?;
                SedOp::Substitute {
                    regex,
                    replacement,
                    occurrence,
                    print_on_match,
                }
            }
            'y' => {
                if idx >= chars.len() {
                    return Err("unterminated 'y' command".into());
                }
                let delim = chars[idx];
                let (src, after_src) = parse_delimited(&chars, idx + 1, delim)?;
                let (dst, after_dst) = parse_delimited(&chars, after_src, delim)?;
                idx = after_dst;
                let sv: Vec<char> = src.chars().collect();
                let dv: Vec<char> = dst.chars().collect();
                if sv.len() != dv.len() {
                    return Err("'y' command strings must have equal character lengths".into());
                }
                SedOp::Transliterate(sv, dv)
            }
            'a' | 'i' | 'c' => {
                if idx < chars.len() && chars[idx] == '\\' {
                    idx += 1;
                    if idx < chars.len() && chars[idx] == '\n' {
                        idx += 1;
                    }
                } else {
                    while idx < chars.len() && matches!(chars[idx], ' ' | '\t') {
                        idx += 1;
                    }
                }
                let start = idx;
                while idx < chars.len() && chars[idx] != '\n' {
                    idx += 1;
                }
                let text: String = chars[start..idx].iter().collect();
                match op_ch {
                    'a' => SedOp::Append(text),
                    'i' => SedOp::Insert(text),
                    _ => SedOp::Change(text),
                }
            }
            other => return Err(format!("unsupported sed command '{other}'")),
        };

        cmds.push(SedCmd { range, negated, op });
    }
    Ok(cmds)
}

fn expand_sed_replacement(repl: &str, caps: &Captures<'_>) -> String {
    let chars: Vec<char> = repl.chars().collect();
    let mut out = String::with_capacity(repl.len() + 16);
    let mut i = 0usize;
    let whole = caps.get(0).map_or("", |m| m.as_str());
    while i < chars.len() {
        let ch = chars[i];
        if ch == '&' {
            out.push_str(whole);
            i += 1;
            continue;
        }
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match next {
                '0' => out.push_str(whole),
                '1'..='9' => {
                    let grp = (next as usize) - ('0' as usize);
                    if let Some(m) = caps.get(grp) {
                        out.push_str(m.as_str());
                    }
                }
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '&' => out.push('&'),
                '\\' => out.push('\\'),
                other => out.push(other),
            }
            i += 2;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn addr_matches(addr: &SedAddr, line_no: usize, is_last: bool, line: &str) -> bool {
    match addr {
        SedAddr::Line(n) => line_no == *n,
        SedAddr::Last => is_last,
        SedAddr::Regex(re) => re.is_match(line),
    }
}

fn run_sed_on_lines(
    raw_bytes: &[u8],
    cmds: &[SedCmd],
    quiet: bool,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let text = String::from_utf8_lossy(raw_bytes);
    let mut lines: Vec<(&str, &str)> = Vec::new();
    let mut pos = 0usize;
    let s = text.as_ref();
    while pos < s.len() {
        if let Some(rel_nl) = s[pos..].find('\n') {
            let nl_idx = pos + rel_nl;
            if nl_idx > pos && s.as_bytes()[nl_idx - 1] == b'\r' {
                lines.push((&s[pos..nl_idx - 1], "\r\n"));
            } else {
                lines.push((&s[pos..nl_idx], "\n"));
            }
            pos = nl_idx + 1;
        } else {
            lines.push((&s[pos..], ""));
            break;
        }
    }

    let total = lines.len();
    let mut span_active = vec![false; cmds.len()];

    for (zero_idx, (raw_line, ending)) in lines.into_iter().enumerate() {
        let line_no = zero_idx + 1;
        let is_last = line_no == total;
        let default_eol = if ending.is_empty() { "\n" } else { ending };
        let mut pattern_space = raw_line.to_string();
        let mut deleted = false;
        let mut quit_after = false;
        let mut appends: Vec<String> = Vec::new();

        for (c_idx, cmd) in cmds.iter().enumerate() {
            let raw_hit = match &cmd.range {
                SedRange::All => true,
                SedRange::Single(a) => addr_matches(a, line_no, is_last, &pattern_space),
                SedRange::Span(a1, a2) => {
                    if !span_active[c_idx] {
                        if addr_matches(a1, line_no, is_last, &pattern_space) {
                            if let SedAddr::Line(end_n) = a2 {
                                if *end_n > line_no {
                                    span_active[c_idx] = true;
                                }
                            } else if !addr_matches(a2, line_no, is_last, &pattern_space) {
                                span_active[c_idx] = true;
                            }
                            true
                        } else {
                            false
                        }
                    } else {
                        if addr_matches(a2, line_no, is_last, &pattern_space) {
                            span_active[c_idx] = false;
                        }
                        true
                    }
                }
            };
            let matched = if cmd.negated { !raw_hit } else { raw_hit };
            if !matched {
                continue;
            }

            match &cmd.op {
                SedOp::Delete => {
                    deleted = true;
                    break;
                }
                SedOp::Print => {
                    write!(out, "{pattern_space}{default_eol}")?;
                }
                SedOp::Quit => {
                    quit_after = true;
                    break;
                }
                SedOp::Insert(txt) => {
                    write!(out, "{txt}{default_eol}")?;
                }
                SedOp::Append(txt) => {
                    appends.push(txt.clone());
                }
                SedOp::Change(txt) => {
                    write!(out, "{txt}{default_eol}")?;
                    deleted = true;
                    break;
                }
                SedOp::Transliterate(sv, dv) => {
                    pattern_space = pattern_space
                        .chars()
                        .map(|ch| {
                            sv.iter()
                                .position(|&s_ch| s_ch == ch)
                                .and_then(|p| dv.get(p).copied())
                                .unwrap_or(ch)
                        })
                        .collect();
                }
                SedOp::Substitute {
                    regex,
                    replacement,
                    occurrence,
                    print_on_match,
                } => {
                    let mut sub_happened = false;
                    match occurrence {
                        SubOccurrence::Global => {
                            if regex.is_match(&pattern_space) {
                                sub_happened = true;
                                pattern_space = regex
                                    .replace_all(&pattern_space, |caps: &Captures<'_>| {
                                        expand_sed_replacement(replacement, caps)
                                    })
                                    .into_owned();
                            }
                        }
                        SubOccurrence::First => {
                            if regex.is_match(&pattern_space) {
                                sub_happened = true;
                                pattern_space = regex
                                    .replace(&pattern_space, |caps: &Captures<'_>| {
                                        expand_sed_replacement(replacement, caps)
                                    })
                                    .into_owned();
                            }
                        }
                        SubOccurrence::Nth(target_n) => {
                            let mut seen = 0usize;
                            let mut rebuilt = String::with_capacity(pattern_space.len());
                            let mut last_end = 0usize;
                            for caps in regex.captures_iter(&pattern_space) {
                                seen += 1;
                                if seen == *target_n {
                                    if let Some(m) = caps.get(0) {
                                        rebuilt.push_str(&pattern_space[last_end..m.start()]);
                                        rebuilt
                                            .push_str(&expand_sed_replacement(replacement, &caps));
                                        last_end = m.end();
                                        sub_happened = true;
                                    }
                                    break;
                                }
                            }
                            if sub_happened {
                                rebuilt.push_str(&pattern_space[last_end..]);
                                pattern_space = rebuilt;
                            }
                        }
                    }
                    if sub_happened && *print_on_match {
                        write!(out, "{pattern_space}{default_eol}")?;
                    }
                }
            }
        }

        if !deleted && !quiet {
            write!(out, "{pattern_space}{ending}")?;
        }
        for app in appends {
            write!(out, "{app}{default_eol}")?;
        }
        if quit_after {
            break;
        }
    }
    Ok(())
}

fn resolve_path(cwd: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    }
}

impl<SE: ShellExtensions> Builtin<SE> for SedBuiltin {
    type Error = brush_core::Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn execute(
        mut self,
        context: ExecutionContext<'_, SE>,
    ) -> Result<ExecutionResult, Self::Error> {
        let mut stdout = context.stdout();
        let mut stderr = context.stderr();
        if self.show_version {
            let _ = writeln!(
                stdout,
                "sed (codex-native builtin) {}",
                env!("CARGO_PKG_VERSION")
            );
            let _ = stdout.flush();
            return Ok(ExecutionResult::success());
        }
        if self.show_help {
            let _ = writeln!(
                stdout,
                "Usage: sed [-nErV] [-i[SUFFIX]] [-e SCRIPT]... [-f FILE]... [SCRIPT] [FILE...]"
            );
            let _ = stdout.flush();
            return Ok(ExecutionResult::success());
        }
        let cwd = context.shell.working_dir().to_path_buf();

        let mut combined_scripts = std::mem::take(&mut self.scripts);
        for sf in &self.script_files {
            let sf_path = resolve_path(&cwd, sf);
            match std::fs::read_to_string(&sf_path) {
                Ok(content) => combined_scripts.push(content),
                Err(err) => {
                    let _ = writeln!(stderr, "sed: couldn't open file {sf}: {err}");
                    return Ok(ExecutionExitCode::InvalidUsage.into());
                }
            }
        }

        let files: Vec<String> = if combined_scripts.is_empty() {
            if self.positional.is_empty() {
                let _ = writeln!(stderr, "sed: missing script expression");
                return Ok(ExecutionExitCode::InvalidUsage.into());
            }
            let first = self.positional.remove(0);
            combined_scripts.push(first);
            self.positional
        } else {
            self.positional
        };

        let full_program = combined_scripts.join("\n");
        let cmds = match parse_sed_program(&full_program, self.extended_regex) {
            Ok(c) => c,
            Err(err) => {
                let _ = writeln!(stderr, "sed: {err}");
                return Ok(ExecutionExitCode::InvalidUsage.into());
            }
        };

        if let Some(ref suffix) = self.in_place_suffix {
            if files.is_empty() {
                let _ = writeln!(stderr, "sed: -i requires at least one file operand");
                return Ok(ExecutionExitCode::InvalidUsage.into());
            }
            let mut had_err = false;
            for f in files {
                let target = resolve_path(&cwd, &f);
                let orig = match std::fs::read(&target) {
                    Ok(b) => b,
                    Err(err) => {
                        let _ = writeln!(stderr, "sed: can't read {f}: {err}");
                        had_err = true;
                        continue;
                    }
                };
                let mut rendered = Vec::with_capacity(orig.len());
                if let Err(err) = run_sed_on_lines(&orig, &cmds, self.quiet, &mut rendered) {
                    let _ = writeln!(stderr, "sed: error processing {f}: {err}");
                    had_err = true;
                    continue;
                }
                if !suffix.is_empty() {
                    let mut bak_os = target.as_os_str().to_os_string();
                    bak_os.push(suffix);
                    let bak_path = PathBuf::from(bak_os);
                    if let Err(err) = std::fs::write(&bak_path, &orig) {
                        let _ = writeln!(
                            stderr,
                            "sed: failed writing backup {}: {err}",
                            bak_path.display()
                        );
                        had_err = true;
                        continue;
                    }
                }
                let parent = target.parent().unwrap_or(&cwd);
                if let Err(err) =
                    cnx_protocol::paths::atomic_replace_bytes(parent, &target, &rendered, false)
                {
                    let _ = writeln!(stderr, "sed: failed updating {f}: {err}");
                    had_err = true;
                }
            }
            return Ok(if had_err {
                ExecutionResult::general_error()
            } else {
                ExecutionResult::success()
            });
        }

        if files.is_empty() {
            let mut raw = Vec::new();
            let mut stdin = context.stdin();
            let _ = stdin.read_to_end(&mut raw);
            run_sed_on_lines(&raw, &cmds, self.quiet, &mut stdout)?;
            return Ok(ExecutionResult::success());
        }

        let mut combined = Vec::new();
        let mut had_err = false;
        for f in files {
            if f == "-" {
                let mut stdin = context.stdin();
                let _ = stdin.read_to_end(&mut combined);
            } else {
                let p = resolve_path(&cwd, &f);
                match std::fs::read(&p) {
                    Ok(b) => combined.extend_from_slice(&b),
                    Err(err) => {
                        let _ = writeln!(stderr, "sed: can't read {f}: {err}");
                        had_err = true;
                    }
                }
            }
        }
        if !combined.is_empty() || !had_err {
            let _ = BufReader::new(combined.as_slice()).fill_buf();
            run_sed_on_lines(&combined, &cmds, self.quiet, &mut stdout)?;
        }
        Ok(if had_err {
            ExecutionResult::general_error()
        } else {
            ExecutionResult::success()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sed_program_handles_multi_substitute_and_ranges() {
        let cmds = parse_sed_program(
            "s/'per_page': 100/'per_page': 10/; s/len(items) < 100/len(items) < 10/",
            false,
        )
        .expect("parse sed");
        let input = b"params = {'per_page': 100}\nif len(items) < 100:\n    pass\n";
        let mut out = Vec::new();
        run_sed_on_lines(input, &cmds, false, &mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "params = {'per_page': 10}\nif len(items) < 10:\n    pass\n"
        );
    }

    #[test]
    fn sed_quiet_line_range_print_and_delete() {
        let cmds = parse_sed_program("2,3p", false).unwrap();
        let mut out = Vec::new();
        run_sed_on_lines(b"a\nb\nc\nd\n", &cmds, true, &mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "b\nc\n");

        let del_cmds = parse_sed_program("/^#/d", false).unwrap();
        let mut out2 = Vec::new();
        run_sed_on_lines(b"# comment\nkeep\n", &del_cmds, false, &mut out2).unwrap();
        assert_eq!(String::from_utf8(out2).unwrap(), "keep\n");
    }
}
