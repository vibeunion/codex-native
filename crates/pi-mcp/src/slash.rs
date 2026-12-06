use super::protocol::McpPromptArgument;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSlashInvocation {
    pub server: String,
    pub prompt_name: String,
    pub arguments: HashMap<String, String>,
    pub trailing_text: String,
}

fn split_shell_like_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None => {
                if ch.is_whitespace() {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                } else if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else {
                    cur.push(ch);
                }
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Parses `/mcp:<server>:<prompt_name> [key=value ... | positional text]` invocations.
pub fn parse_mcp_slash_invocation(
    input: &str,
    declared_args: &[McpPromptArgument],
) -> Option<McpSlashInvocation> {
    let trimmed = input.trim_start();
    let after_prefix = trimmed.strip_prefix("/mcp:")?;
    let (cmd_part, rest) = after_prefix
        .split_once(char::is_whitespace)
        .unwrap_or((after_prefix, ""));
    let (server, prompt_name) = cmd_part.split_once(':')?;
    let server = server.trim();
    let prompt_name = prompt_name.trim();
    if server.is_empty() || prompt_name.is_empty() {
        return None;
    }

    let mut arguments = HashMap::new();
    let mut positional = Vec::new();
    for tok in split_shell_like_tokens(rest) {
        if let Some((k, v)) = tok.split_once('=') {
            let key = k.trim();
            if !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                arguments.insert(key.to_string(), v.to_string());
                continue;
            }
        }
        positional.push(tok);
    }

    let mut trailing_text = String::new();
    if !positional.is_empty() {
        let joined = positional.join(" ");
        if arguments.is_empty() {
            if let Some(arg) = declared_args
                .iter()
                .find(|a| a.required)
                .or_else(|| declared_args.first())
            {
                arguments.insert(arg.name.clone(), joined);
            } else {
                trailing_text = joined;
            }
        } else {
            trailing_text = joined;
        }
    }

    Some(McpSlashInvocation {
        server: server.to_string(),
        prompt_name: prompt_name.to_string(),
        arguments,
        trailing_text,
    })
}
