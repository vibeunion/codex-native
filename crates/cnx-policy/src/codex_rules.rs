//! Parser and policy adapter for Codex `~/.codex/rules/*.rules` (`prefix_rule(...)`).

use crate::runtime::{ApprovalRule, ApprovalRuleAction, ApprovalRuleScope, ApprovalRuleSource};
use cnx_providers::codex_config::default_codex_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

const MAX_VARIANTS_PER_RULE: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexRuleDecision {
    Allow,
    Prompt,
    Forbidden,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexPrefixRule {
    pub pattern_variants: Vec<Vec<String>>,
    pub decision: CodexRuleDecision,
    pub justification: Option<String>,
    pub source_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    Str(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Equals,
}

fn tokenize(input: &str) -> Vec<Token> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    let mut tokens = Vec::new();

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        match ch {
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            '[' => {
                tokens.push(Token::LBracket);
                i += 1;
            }
            ']' => {
                tokens.push(Token::RBracket);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            '=' => {
                tokens.push(Token::Equals);
                i += 1;
            }
            '"' | '\'' => {
                let quote = ch;
                i += 1;
                let mut s = String::new();
                while i < chars.len() {
                    let c = chars[i];
                    if c == '\\' && i + 1 < chars.len() {
                        let next = chars[i + 1];
                        match next {
                            'n' => s.push('\n'),
                            'r' => s.push('\r'),
                            't' => s.push('\t'),
                            '\\' => s.push('\\'),
                            '"' => s.push('"'),
                            '\'' => s.push('\''),
                            other => {
                                s.push('\\');
                                s.push(other);
                            }
                        }
                        i += 2;
                        continue;
                    }
                    if c == quote {
                        i += 1;
                        break;
                    }
                    s.push(c);
                    i += 1;
                }
                tokens.push(Token::Str(s));
            }
            c if c.is_ascii_alphanumeric() || c == '_' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '-')
                {
                    i += 1;
                }
                let ident: String = chars[start..i].iter().collect();
                tokens.push(Token::Ident(ident));
            }
            _ => {
                i += 1;
            }
        }
    }
    tokens
}

#[derive(Debug, Clone)]
enum Expr {
    Str(String),
    List(Vec<Expr>),
    Ident(String),
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&Token> {
        let tok = self.tokens.get(self.pos);
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn parse_expr(&mut self, depth: usize) -> Option<Expr> {
        const MAX_EXPR_DEPTH: usize = 16;
        if depth >= MAX_EXPR_DEPTH {
            return None;
        }
        match self.next()?.clone() {
            Token::Str(s) => Some(Expr::Str(s)),
            Token::Ident(id) => Some(Expr::Ident(id)),
            Token::LBracket => {
                let mut items = Vec::new();
                while let Some(tok) = self.peek() {
                    if *tok == Token::RBracket {
                        self.next();
                        break;
                    }
                    if *tok == Token::Comma {
                        self.next();
                        continue;
                    }
                    if let Some(item) = self.parse_expr(depth + 1) {
                        items.push(item);
                    } else {
                        break;
                    }
                }
                Some(Expr::List(items))
            }
            _ => None,
        }
    }

    fn skip_balanced_parens(&mut self) {
        let mut depth = 1usize;
        while let Some(tok) = self.next() {
            match tok {
                Token::LParen => depth += 1,
                Token::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }
}

fn expand_pattern_expr(expr: &Expr) -> Vec<Vec<String>> {
    match expr {
        Expr::Str(s) => vec![vec![s.clone()]],
        Expr::Ident(s) => vec![vec![s.clone()]],
        Expr::List(items) => {
            let mut acc: Vec<Vec<String>> = vec![Vec::new()];
            for item in items {
                let alts: Vec<Vec<String>> = match item {
                    Expr::Str(s) => vec![vec![s.clone()]],
                    Expr::Ident(s) => vec![vec![s.clone()]],
                    Expr::List(choices) => {
                        // A nested list in Codex prefix_rule represents alternatives at this position.
                        choices
                            .iter()
                            .map(|c| match c {
                                Expr::Str(s) => vec![s.clone()],
                                Expr::Ident(s) => vec![s.clone()],
                                Expr::List(sub) => sub
                                    .iter()
                                    .filter_map(|x| match x {
                                        Expr::Str(s) | Expr::Ident(s) => Some(s.clone()),
                                        _ => None,
                                    })
                                    .collect(),
                            })
                            .collect()
                    }
                };
                if alts.is_empty() {
                    continue;
                }
                let mut next_acc = Vec::new();
                for prefix in &acc {
                    for alt in &alts {
                        let mut combined = prefix.clone();
                        combined.extend(alt.iter().cloned());
                        next_acc.push(combined);
                        if next_acc.len() > MAX_VARIANTS_PER_RULE {
                            return Vec::new();
                        }
                    }
                }
                acc = next_acc;
            }
            acc
        }
    }
}

pub fn parse_codex_rules_str(raw: &str, source_file: Option<&str>) -> Vec<CodexPrefixRule> {
    let tokens = tokenize(raw);
    let mut parser = Parser::new(&tokens);
    let mut rules = Vec::new();

    while let Some(tok) = parser.next().cloned() {
        if let Token::Ident(name) = tok {
            if name == "prefix_rule" && matches!(parser.peek(), Some(Token::LParen)) {
                parser.next(); // consume '('
                let mut pattern_expr: Option<Expr> = None;
                let mut decision = CodexRuleDecision::Allow;
                let mut justification: Option<String> = None;

                while let Some(cur) = parser.peek().cloned() {
                    if cur == Token::RParen {
                        parser.next();
                        break;
                    }
                    if cur == Token::Comma {
                        parser.next();
                        continue;
                    }
                    if let Token::Ident(arg_name) = cur {
                        if matches!(parser.tokens.get(parser.pos + 1), Some(Token::Equals)) {
                            parser.next(); // ident
                            parser.next(); // '='
                            if let Some(val) = parser.parse_expr(0) {
                                match arg_name.as_str() {
                                    "pattern" => pattern_expr = Some(val),
                                    "decision" => {
                                        if let Expr::Str(d) | Expr::Ident(d) = val {
                                            decision = match d.trim().to_ascii_lowercase().as_str()
                                            {
                                                "allow" => CodexRuleDecision::Allow,
                                                "forbidden" | "deny" => {
                                                    CodexRuleDecision::Forbidden
                                                }
                                                _ => CodexRuleDecision::Prompt,
                                            };
                                        }
                                    }
                                    "justification" => {
                                        if let Expr::Str(j) = val {
                                            justification = Some(j);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            continue;
                        }
                    }
                    // Positional argument fallback (first positional = pattern)
                    if let Some(val) = parser.parse_expr(0) {
                        if pattern_expr.is_none() {
                            pattern_expr = Some(val);
                        }
                    } else {
                        parser.skip_balanced_parens();
                        break;
                    }
                }

                if let Some(expr) = pattern_expr {
                    let variants: Vec<Vec<String>> = expand_pattern_expr(&expr)
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .collect();
                    if !variants.is_empty() {
                        rules.push(CodexPrefixRule {
                            pattern_variants: variants,
                            decision,
                            justification,
                            source_file: source_file.map(str::to_string),
                        });
                    }
                }
            }
        }
    }

    rules
}

fn unwrap_shell_variant_to_pattern(tokens: &[String]) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }
    if tokens.len() >= 3 {
        let shell_bin = Path::new(&tokens[0])
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&tokens[0]);
        if matches!(shell_bin, "sh" | "zsh" | "bash") && matches!(tokens[1].as_str(), "-c" | "-lc")
        {
            let inner = tokens[2].trim();
            if inner.is_empty() {
                return None;
            }
            return Some(format!("{inner} *"));
        }
    }
    let joined = tokens
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if joined.is_empty() {
        None
    } else {
        Some(format!("{joined} *"))
    }
}

pub fn codex_rules_to_approval_rules(parsed: &[CodexPrefixRule]) -> Vec<ApprovalRule> {
    let mut out = Vec::new();
    for (r_idx, rule) in parsed.iter().enumerate() {
        let action = match rule.decision {
            CodexRuleDecision::Allow => ApprovalRuleAction::Allow,
            CodexRuleDecision::Forbidden => ApprovalRuleAction::Deny,
            CodexRuleDecision::Prompt => continue,
        };
        for (v_idx, variant) in rule.pattern_variants.iter().enumerate() {
            let Some(pattern) = unwrap_shell_variant_to_pattern(variant) else {
                continue;
            };
            out.push(ApprovalRule {
                id: format!("codex-rule-{r_idx}-{v_idx}"),
                tool: "bash".into(),
                pattern,
                action,
                scope: ApprovalRuleScope::Global,
                enabled: true,
                source: ApprovalRuleSource::ExternalCodexLive,
            });
        }
    }
    out
}

pub fn load_codex_prefix_rules(codex_home: &Path) -> Vec<CodexPrefixRule> {
    let rules_dir = codex_home.join("rules");
    let Ok(rd) = fs::read_dir(&rules_dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("rules"))
        })
        .collect();
    files.sort();

    let mut all_parsed = Vec::new();
    for file in files {
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let fname = file
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_string);
        all_parsed.extend(parse_codex_rules_str(&raw, fname.as_deref()));
    }
    all_parsed
}

pub fn load_codex_approval_rules(codex_home: &Path) -> Vec<ApprovalRule> {
    let all_parsed = load_codex_prefix_rules(codex_home);
    codex_rules_to_approval_rules(&all_parsed)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleEvaluationResult {
    pub decision: CodexRuleDecision,
    pub matched_pattern: Vec<String>,
    pub justification: Option<String>,
    pub source_file: Option<String>,
}

fn split_shell_words(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;
    for ch in input.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' && q == '"' {
                escape = true;
            } else if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if ch == '\\' {
            escape = true;
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Evaluates a shell command against Starlark prefix rules using Codex precedence (`Forbidden > Prompt > Allow`).
pub fn evaluate_command_against_rules(
    command: &str,
    rules: &[CodexPrefixRule],
) -> Option<RuleEvaluationResult> {
    let words = split_shell_words(command.trim());
    if words.is_empty() {
        return None;
    }
    let rank = |d: CodexRuleDecision| -> u8 {
        match d {
            CodexRuleDecision::Allow => 1,
            CodexRuleDecision::Prompt => 2,
            CodexRuleDecision::Forbidden => 3,
        }
    };
    let mut best: Option<(u8, usize, RuleEvaluationResult)> = None;
    for rule in rules {
        for variant in &rule.pattern_variants {
            if variant.is_empty() || words.len() < variant.len() {
                continue;
            }
            if words[..variant.len()] == variant[..] {
                let r = rank(rule.decision);
                let len = variant.len();
                let replace = match &best {
                    None => true,
                    Some((br, blen, _)) => r > *br || (r == *br && len > *blen),
                };
                if replace {
                    best = Some((
                        r,
                        len,
                        RuleEvaluationResult {
                            decision: rule.decision,
                            matched_pattern: variant.clone(),
                            justification: rule.justification.clone(),
                            source_file: rule.source_file.clone(),
                        },
                    ));
                }
            }
        }
    }
    best.map(|(_, _, res)| res)
}

/// Appends a `prefix_rule(...)` statement to `<rules_dir>/managed-user.rules` cleanly.
pub fn append_managed_prefix_rule(
    rules_dir: &Path,
    tokens: &[String],
    decision: CodexRuleDecision,
    justification: Option<&str>,
) -> anyhow::Result<std::path::PathBuf> {
    let clean: Vec<String> = tokens
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    anyhow::ensure!(!clean.is_empty(), "Rule command prefix must not be empty");
    fs::create_dir_all(rules_dir)?;
    let path = rules_dir.join("managed-user.rules");
    let pattern_lit = clean
        .iter()
        .map(|tok| format!("{tok:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    let dec_str = match decision {
        CodexRuleDecision::Allow => "allow",
        CodexRuleDecision::Prompt => "prompt",
        CodexRuleDecision::Forbidden => "forbidden",
    };
    let mut stmt = format!("prefix_rule(pattern=[{pattern_lit}], decision=\"{dec_str}\"");
    if let Some(j) = justification.map(str::trim).filter(|s| !s.is_empty()) {
        stmt.push_str(&format!(", justification={j:?}"));
    }
    stmt.push_str(")\n");

    use std::io::Write;
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    f.write_all(stmt.as_bytes())?;
    Ok(path)
}

pub fn load_default_codex_approval_rules() -> Vec<ApprovalRule> {
    let Some(dir) = default_codex_dir() else {
        return Vec::new();
    };
    load_codex_approval_rules(&dir)
}

fn fnv1a_rule_id(tool: &str, pattern: &str, action: ApprovalRuleAction) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    let act = match action {
        ApprovalRuleAction::Allow => "allow",
        ApprovalRuleAction::Deny => "deny",
    };
    for part in [tool.trim(), "|", pattern.trim(), "|", act] {
        for byte in part.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    format!("codex-imported-{hash:016x}")
}

pub fn import_codex_approval_rules(codex_home: &Path) -> Vec<ApprovalRule> {
    let mut rules = load_codex_approval_rules(codex_home);
    for rule in &mut rules {
        rule.id = fnv1a_rule_id(&rule.tool, &rule.pattern, rule.action);
        rule.scope = ApprovalRuleScope::Global;
        rule.source = ApprovalRuleSource::CodexImported;
    }
    rules
}

pub fn merge_codex_approval_rules(
    existing: &mut Vec<ApprovalRule>,
    incoming: Vec<ApprovalRule>,
) -> usize {
    let mut seen: std::collections::HashSet<(String, String, u8)> = existing
        .iter()
        .map(|r| {
            let act = match r.action {
                ApprovalRuleAction::Allow => 0,
                ApprovalRuleAction::Deny => 1,
            };
            (r.tool.trim().to_string(), r.pattern.trim().to_string(), act)
        })
        .collect();
    let mut added = 0usize;
    for rule in incoming {
        let act = match rule.action {
            ApprovalRuleAction::Allow => 0,
            ApprovalRuleAction::Deny => 1,
        };
        let key = (
            rule.tool.trim().to_string(),
            rule.pattern.trim().to_string(),
            act,
        );
        if seen.insert(key) {
            existing.push(rule);
            added += 1;
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{evaluate_tool_policy_with_rules, PolicyProfile, ToolPolicyVerdict};
    use cnx_sandbox::sandbox::SandboxMode;
    use serde_json::json;

    #[test]
    fn parses_multiline_nested_lists_and_shell_wrapped_prefix_rules() {
        let src = r#"
# Comment line
prefix_rule(pattern=["bun", "install"], decision="allow")
prefix_rule(
    pattern=["git", ["status", "diff"]],
    decision="allow",
    justification="Read-only git checks"
)
prefix_rule(
    pattern=["/bin/zsh", "-lc", "cargo test --workspace"],
    decision="allow"
)
prefix_rule(
    pattern=["rm", "-rf"],
    decision="forbidden",
    justification="Dangerous delete"
)
prefix_rule(
    pattern=["docker", "push"],
    decision="prompt"
)
"#;
        let parsed = parse_codex_rules_str(src, Some("default.rules"));
        assert_eq!(parsed.len(), 5);
        assert_eq!(parsed[1].pattern_variants.len(), 2);
        assert_eq!(parsed[1].pattern_variants[0], vec!["git", "status"]);
        assert_eq!(parsed[1].pattern_variants[1], vec!["git", "diff"]);

        let approval_rules = codex_rules_to_approval_rules(&parsed);
        // 1 (bun) + 2 (git status/diff) + 1 (cargo test) + 1 (rm -rf); prompt is skipped
        assert_eq!(approval_rules.len(), 5);

        let allow_verdict = evaluate_tool_policy_with_rules(
            PolicyProfile::CodexStrict,
            "bash",
            &json!({"command": "cargo test --workspace --nocapture"}),
            true,
            SandboxMode::WorkspaceWrite,
            &approval_rules,
        );
        assert_eq!(allow_verdict, ToolPolicyVerdict::Allow);

        let deny_verdict = evaluate_tool_policy_with_rules(
            PolicyProfile::CodexStrict,
            "bash",
            &json!({"command": "rm -rf ./tmp"}),
            true,
            SandboxMode::WorkspaceWrite,
            &approval_rules,
        );
        assert!(matches!(deny_verdict, ToolPolicyVerdict::Deny { .. }));
    }

    #[test]
    fn loads_rules_files_from_codex_home_dir() {
        let dir = tempfile::tempdir().unwrap();
        let rules_dir = dir.path().join("rules");
        fs::create_dir_all(&rules_dir).unwrap();
        fs::write(
            rules_dir.join("default.rules"),
            r#"prefix_rule(pattern=["npm", "view"], decision="allow")"#,
        )
        .unwrap();
        let rules = load_codex_approval_rules(dir.path());
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].pattern, "npm view *");
        assert_eq!(rules[0].action, ApprovalRuleAction::Allow);
        assert_eq!(rules[0].source, ApprovalRuleSource::ExternalCodexLive);
    }

    #[test]
    fn imports_codex_rules_with_source_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let rules_dir = dir.path().join("rules");
        fs::create_dir_all(&rules_dir).unwrap();
        fs::write(
            rules_dir.join("default.rules"),
            "prefix_rule(pattern=[\"cargo\", \"test\"], decision=\"allow\")\nprefix_rule(pattern=[\"rm\", \"-rf\"], decision=\"forbidden\")\n",
        )
        .unwrap();

        let imported = import_codex_approval_rules(dir.path());
        assert_eq!(imported.len(), 2);
        assert!(imported
            .iter()
            .all(|r| r.source == ApprovalRuleSource::CodexImported));

        let mut persisted = Vec::new();
        assert_eq!(
            merge_codex_approval_rules(&mut persisted, imported.clone()),
            2
        );
        assert_eq!(merge_codex_approval_rules(&mut persisted, imported), 0);
        assert_eq!(persisted.len(), 2);
    }

    #[test]
    fn evaluates_command_rules_by_strict_precedence_and_appends_managed_rule() {
        let dir = tempfile::tempdir().unwrap();
        let rules_dir = dir.path().join("rules");
        append_managed_prefix_rule(
            &rules_dir,
            &["git".into(), "push".into()],
            CodexRuleDecision::Prompt,
            Some("Confirm pushes"),
        )
        .unwrap();
        append_managed_prefix_rule(
            &rules_dir,
            &["git".into(), "push".into(), "--force".into()],
            CodexRuleDecision::Forbidden,
            Some("Never force push"),
        )
        .unwrap();

        let loaded = load_codex_prefix_rules(dir.path());
        assert_eq!(loaded.len(), 2);

        let eval_safe = evaluate_command_against_rules("git push origin main", &loaded).unwrap();
        assert_eq!(eval_safe.decision, CodexRuleDecision::Prompt);

        let eval_force =
            evaluate_command_against_rules("git push --force origin main", &loaded).unwrap();
        assert_eq!(eval_force.decision, CodexRuleDecision::Forbidden);
        assert_eq!(
            eval_force.justification.as_deref(),
            Some("Never force push")
        );
    }

    #[test]
    fn unknown_decision_fails_closed_and_excessive_nesting_does_not_overflow() {
        let rules = parse_codex_rules_str(
            r#"prefix_rule(pattern=["git", "clean"], decision="unknown_mode")"#,
            None,
        );
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].decision, CodexRuleDecision::Prompt);

        let deeply_nested = format!(
            "prefix_rule(pattern={}echo{} )",
            "[".repeat(64),
            "]".repeat(64)
        );
        assert!(parse_codex_rules_str(&deeply_nested, None).is_empty());
    }
}
