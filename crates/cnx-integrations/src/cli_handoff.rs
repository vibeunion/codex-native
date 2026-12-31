//! Shared session handoff store & argument parser for interactive `cnx-cli`.

use anyhow::{bail, Context, Result};
use cnx_protocol::session::Session;
use std::fs;
use std::path::{Path, PathBuf};

pub fn default_shared_sessions_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    match home {
        Some(dir) => dir.join(".codex-native").join("shared_sessions"),
        None => std::env::temp_dir().join("codex-native-shared-sessions"),
    }
}

fn sanitize_session_filename(id: &str) -> String {
    let clean: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "session.json".to_string()
    } else {
        format!("{clean}.json")
    }
}

pub fn shared_session_file_in(dir: &Path, id: &str) -> PathBuf {
    dir.join(sanitize_session_filename(id))
}

pub fn save_shared_session(dir: &Path, session: &Session) -> Result<PathBuf> {
    fs::create_dir_all(dir)
        .with_context(|| format!("Failed to create shared sessions dir {}", dir.display()))?;
    let path = shared_session_file_in(dir, &session.id);
    session.save_to_file(&path)?;
    Ok(path)
}

pub fn load_shared_session(dir: &Path, id: &str) -> Result<Session> {
    let path = shared_session_file_in(dir, id);
    if path.is_file() {
        return Session::load_from_file(&path);
    }
    // Prefix fallback
    for cand in list_shared_sessions(dir) {
        if cand.id.starts_with(id) {
            return Ok(cand);
        }
    }
    bail!("Shared session '{id}' not found in {}", dir.display())
}

pub fn list_shared_sessions(dir: &Path) -> Vec<Session> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut list: Vec<Session> = rd
        .flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        .filter_map(|e| Session::load_from_file(&e.path()).ok())
        .collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    list
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Repl,
    Resume { id: Option<String> },
    Fork { id: String },
    List,
    Review { base: String },
    Apply { session_id: String },
    Mcp { action: String },
    McpServer,
    Lsp { path: Option<String> },
    Completion { shell: String },
    Doctor { clean: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    pub command: CliCommand,
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub api_base: Option<String>,
    pub api_key: Option<String>,
    pub sandbox: String,
    pub trust: bool,
    pub json: bool,
    pub zh: bool,
}

pub fn parse_cli_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliArgs> {
    let raw: Vec<String> = args.into_iter().collect();
    let mut cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut model = None;
    let mut api_base = None;
    let mut api_key = None;
    let mut sandbox = "workspace_write".to_string();
    let mut review_base = "HEAD".to_string();
    let mut clean_cache = false;
    let mut trust = false;
    let mut json = false;
    let mut zh = false;
    let mut positionals: Vec<String> = Vec::new();

    let mut i = 0;
    while i < raw.len() {
        let arg = &raw[i];
        match arg.as_str() {
            "--cd" | "-C" => {
                i += 1;
                let v = raw.get(i).context("Missing value for --cd")?;
                cwd = PathBuf::from(v);
            }
            "--model" | "-m" => {
                i += 1;
                model = Some(raw.get(i).context("Missing value for --model")?.clone());
            }
            "--api-base" => {
                i += 1;
                api_base = Some(raw.get(i).context("Missing value for --api-base")?.clone());
            }
            "--api-key" => {
                i += 1;
                api_key = Some(raw.get(i).context("Missing value for --api-key")?.clone());
            }
            "--sandbox" => {
                i += 1;
                sandbox = raw.get(i).context("Missing value for --sandbox")?.clone();
            }
            "--base" => {
                i += 1;
                review_base = raw.get(i).context("Missing value for --base")?.clone();
            }
            "--clean" => {
                clean_cache = true;
            }
            "--trust" => {
                trust = true;
            }
            "--json" => {
                json = true;
            }
            "--zh" => {
                zh = true;
            }
            "--help" | "-h" => {
                bail!("Usage: cnx-cli [resume [id] | fork <id> | list | review [--base <ref>] | apply <session_id> | mcp [list|test] | lsp [path] | completion <zsh|bash|fish> | doctor [--clean] [--zh] [--json]] [--cd <dir>] [--model <id>] [--sandbox <read_only|workspace_write|danger_full_access>] [--trust]");
            }
            other if other.starts_with('-') => {
                bail!("Unknown flag: {other}");
            }
            pos => positionals.push(pos.to_string()),
        }
        i += 1;
    }

    let command = match positionals.first().map(String::as_str) {
        Some("list") => CliCommand::List,
        Some("resume") => CliCommand::Resume {
            id: positionals.get(1).cloned(),
        },
        Some("fork") => {
            let id = positionals
                .get(1)
                .cloned()
                .context("fork subcommand requires a session id")?;
            CliCommand::Fork { id }
        }
        Some("review") => CliCommand::Review { base: review_base },
        Some("apply") => {
            let session_id = positionals
                .get(1)
                .cloned()
                .context("apply subcommand requires a session_id")?;
            CliCommand::Apply { session_id }
        }
        Some("mcp") => CliCommand::Mcp {
            action: positionals
                .get(1)
                .cloned()
                .unwrap_or_else(|| "list".to_string()),
        },
        Some("mcp-server") => CliCommand::McpServer,
        Some("lsp") => CliCommand::Lsp {
            path: positionals
                .get(1)
                .filter(|s| *s != "check")
                .cloned()
                .or_else(|| positionals.get(2).cloned()),
        },
        Some("completion") => {
            let shell = positionals
                .get(1)
                .cloned()
                .unwrap_or_else(|| "zsh".to_string());
            CliCommand::Completion { shell }
        }
        Some("doctor") => CliCommand::Doctor { clean: clean_cache },
        _ => CliCommand::Repl,
    };

    Ok(CliArgs {
        command,
        cwd,
        model,
        api_base,
        api_key,
        sandbox,
        trust,
        json,
        zh,
    })
}

pub fn default_cli_history_path() -> PathBuf {
    cnx_providers::codex_config::default_managed_data_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("codex-native"))
        .join("cli_history")
}

pub fn load_cli_history(path: &Path, limit: usize) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let lines: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let start = lines.len().saturating_sub(limit);
    lines[start..].to_vec()
}

pub fn append_cli_history(path: &Path, entry: &str) {
    let clean = entry.replace('\n', " ").trim().to_string();
    if clean.is_empty() {
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        use std::io::Write;
        let _ = writeln!(f, "{clean}");
    }
}

pub fn colorize_unified_diff(diff: &str) -> String {
    let mut out = String::with_capacity(diff.len() + 256);
    for line in diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff --git") {
            out.push_str("\x1b[1m");
            out.push_str(line);
            out.push_str("\x1b[0m\n");
        } else if line.starts_with("@@") {
            out.push_str("\x1b[36m");
            out.push_str(line);
            out.push_str("\x1b[0m\n");
        } else if line.starts_with('+') {
            out.push_str("\x1b[32m");
            out.push_str(line);
            out.push_str("\x1b[0m\n");
        } else if line.starts_with('-') {
            out.push_str("\x1b[31m");
            out.push_str(line);
            out.push_str("\x1b[0m\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

pub fn generate_shell_completion(shell: &str) -> Result<String> {
    match shell.trim().to_ascii_lowercase().as_str() {
        "zsh" => Ok(r#"#compdef cnx-cli
_cnx_cli() {
  local -a subcmds
  subcmds=(
    'list:List shared sessions'
    'resume:Resume a shared session'
    'fork:Fork an existing session'
    'review:AI review diff against base branch'
    'apply:Inspect or apply session worktree changes'
    'mcp:List or test MCP servers'
    'mcp-server:Serve codex/codex-reply over MCP stdio'
    'lsp:Check LSP diagnostics'
    'completion:Generate shell completion'
    'doctor:Inspect local environment health and cache size'
  )
  _describe 'subcommand' subcmds
}
compdef _cnx_cli cnx-cli
"#
        .to_string()),
        "bash" => Ok(r#"_cnx_cli_completions() {
  local cur="${COMP_WORDS[COMP_CWORD]}"
  COMPREPLY=( $(compgen -W "list resume fork review apply mcp lsp completion doctor --clean --zh --json --trust --cd --model --sandbox --base" -- "$cur") )
}
complete -F _cnx_cli_completions cnx-cli
"#
        .to_string()),
        "fish" => Ok(r#"complete -c cnx-cli -n '__fish_use_subcommand' -a 'list resume fork review apply mcp lsp completion doctor'
complete -c cnx-cli -l cd -d 'Workspace directory'
complete -c cnx-cli -l model -d 'Model slug'
complete -c cnx-cli -l sandbox -a 'read_only workspace_write danger_full_access'
complete -c cnx-cli -l base -d 'Base git ref for review'
complete -c cnx-cli -l clean -d 'Clean managed cache older than 7 days'
complete -c cnx-cli -l zh -d 'Render Chinese diagnostics output'
complete -c cnx-cli -l json -d 'Emit machine-readable JSON report'
"#
        .to_string()),
        other => bail!("Unsupported shell '{other}' (expected zsh, bash, or fish)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::types::Message;

    #[test]
    fn shared_sessions_roundtrip_and_cli_args_parse() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = Session::new("task-abc123", "Fix tests");
        s.messages.push(Message::user("check tests"));
        save_shared_session(tmp.path(), &s).unwrap();

        let listed = list_shared_sessions(tmp.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "task-abc123");

        let exact = load_shared_session(tmp.path(), "task-abc123").unwrap();
        assert_eq!(exact.messages.len(), 1);
        let prefix = load_shared_session(tmp.path(), "task-abc").unwrap();
        assert_eq!(prefix.id, "task-abc123");

        let parsed = parse_cli_args(
            [
                "resume",
                "task-abc",
                "--model",
                "gpt-5.4",
                "--sandbox",
                "read_only",
            ]
            .into_iter()
            .map(str::to_string),
        )
        .unwrap();
        assert_eq!(
            parsed.command,
            CliCommand::Resume {
                id: Some("task-abc".into())
            }
        );
        assert_eq!(parsed.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(parsed.sandbox, "read_only");

        let parsed_doc = parse_cli_args(
            ["doctor", "--clean", "--trust", "--zh", "--json"]
                .into_iter()
                .map(str::to_string),
        )
        .unwrap();
        assert_eq!(parsed_doc.command, CliCommand::Doctor { clean: true });
        assert!(parsed_doc.trust);
        assert!(parsed_doc.zh);
        assert!(parsed_doc.json);
    }
}
