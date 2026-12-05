use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveMention<'a> {
    Skill { token_start: usize, query: &'a str },
    File { token_start: usize, query: &'a str },
}

/// Extracts an active `$skill` or `@file` mention from the trailing whitespace-delimited token.
pub(crate) fn extract_active_mention(input: &str) -> Option<ActiveMention<'_>> {
    if super::slash_commands::extract_active_slash_query(input).is_some() {
        return None;
    }

    let token_start = input
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map(|(idx, ch)| idx + ch.len_utf8())
        .unwrap_or(0);

    let token = &input[token_start..];
    if let Some(query) = token.strip_prefix('$') {
        return Some(ActiveMention::Skill { token_start, query });
    }
    if let Some(query) = token.strip_prefix('@') {
        return Some(ActiveMention::File { token_start, query });
    }
    None
}

/// Strips the active mention token beginning at `token_start`, keeping clean spacing
/// before any preceding text.
pub(crate) fn strip_active_mention(input: &str, token_start: usize) -> String {
    let prefix = input.get(..token_start).unwrap_or("");
    if token_start == 0 {
        return String::new();
    }
    let trimmed = prefix.trim_end();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed} ")
    }
}

fn score_fuzzy_match(text: &str, query: &str) -> Option<usize> {
    let text_lower = text.to_lowercase();
    let query_lower = query.trim().to_lowercase();
    if query_lower.is_empty() {
        return Some(0);
    }
    if text_lower.starts_with(&query_lower) {
        return Some(text_lower.len() - query_lower.len());
    }
    if let Some(idx) = text_lower.find(&query_lower) {
        return Some(100 + idx);
    }
    let mut score = 200usize;
    let mut search_from = 0usize;
    for ch in query_lower.chars() {
        let found = text_lower[search_from..].find(ch)?;
        score += found;
        search_from += found + ch.len_utf8();
    }
    Some(score + text_lower.len().saturating_sub(query_lower.len()))
}

pub(crate) fn filter_skills<'a>(
    skills: &'a [pi_agent_core::Skill],
    query: &str,
) -> Vec<&'a pi_agent_core::Skill> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return skills.iter().take(8).collect();
    }
    let mut scored: Vec<(usize, &'a pi_agent_core::Skill)> = skills
        .iter()
        .filter_map(|skill| {
            let best = [
                (skill.id.as_str(), 0usize),
                (skill.name.as_str(), 10usize),
                (skill.name_en.as_str(), 10usize),
                (skill.description.as_str(), 80usize),
                (skill.description_en.as_str(), 80usize),
            ]
            .into_iter()
            .filter_map(|(candidate, weight)| {
                score_fuzzy_match(candidate, &normalized).map(|s| s + weight)
            })
            .min()?;
            Some((best, skill))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| a.id.len().cmp(&b.id.len()))
            .then_with(|| a.id.cmp(&b.id))
    });
    scored.into_iter().take(8).map(|(_, skill)| skill).collect()
}

pub(crate) fn collect_workspace_files(workspace_dir: &Path, max_files: usize) -> Vec<String> {
    let ignore = pi_agent_core::workspace_context::load_ignore_rules(workspace_dir);
    let mut files = Vec::new();
    let mut stack: Vec<PathBuf> = vec![workspace_dir.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if files.len() >= max_files {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect();
        children.sort();
        for path in children.into_iter().rev() {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') || matches!(name, "target" | "node_modules" | "dist") {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let rel = path.strip_prefix(workspace_dir).unwrap_or(&path);
            let is_dir = meta.is_dir();
            if ignore.is_ignored(rel, is_dir) {
                continue;
            }
            if is_dir {
                stack.push(path);
            } else if meta.is_file() {
                files.push(rel.to_string_lossy().replace('\\', "/"));
                if files.len() >= max_files {
                    break;
                }
            }
        }
    }

    files.sort();
    files
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualMentionSpec {
    pub token: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
}

pub const VIRTUAL_MENTIONS: &[VirtualMentionSpec] = &[
    VirtualMentionSpec {
        token: "@diff",
        label_zh: "@diff (当前工作区 Git 变更)",
        label_en: "@diff (Current workspace diff)",
        desc_zh: "注入当前未提交与已暂存的 Git diff 摘要",
        desc_en: "Inject current unstaged + staged git diff",
    },
    VirtualMentionSpec {
        token: "@commit",
        label_zh: "@commit (最近提交记录)",
        label_en: "@commit (Recent commits)",
        desc_zh: "注入最近 8 条提交与 HEAD 变更详情",
        desc_en: "Inject recent commit history and HEAD patch summary",
    },
    VirtualMentionSpec {
        token: "@pr",
        label_zh: "@pr (当前 GitHub PR 上下文)",
        label_en: "@pr (Open GitHub PR context)",
        desc_zh: "注入当前分支 PR 标题、状态与评审意见",
        desc_en: "Inject open PR title, checks, and review comments",
    },
    VirtualMentionSpec {
        token: "@issue",
        label_zh: "@issue (仓库开放 Issue 列表)",
        label_en: "@issue (Open GitHub issues)",
        desc_zh: "注入近期 Open Issues 列表作为参考",
        desc_en: "Inject recent open issues summary",
    },
    VirtualMentionSpec {
        token: "@terminal",
        label_zh: "@terminal (活跃终端最近输出)",
        label_en: "@terminal (Recent PTY output)",
        desc_zh: "注入当前交互终端最近 80 行输出与报错",
        desc_en: "Inject tail 80 lines of the active PTY terminal",
    },
    VirtualMentionSpec {
        token: "@docs",
        label_zh: "@docs (本地缓存网页技术文档)",
        label_en: "@docs (Cached web documentation)",
        desc_zh: "注入本地缓存的网页技术文档索引与摘要（也支持 @doc:<slug>）",
        desc_en: "Inject cached web docs index/excerpts (also supports @doc:<slug>)",
    },
    VirtualMentionSpec {
        token: "@problems",
        label_zh: "@problems (LSP 编译诊断列表)",
        label_en: "@problems (Cached LSP diagnostics)",
        desc_zh: "注入当前工作区已缓存的 LSP 错误与警告诊断列表",
        desc_en: "Inject cached LSP error/warning diagnostics for the workspace",
    },
    VirtualMentionSpec {
        token: "@folder:",
        label_zh: "@folder:<path> (工作区目录清单)",
        label_en: "@folder:<path> (Workspace directory listing)",
        desc_zh: "按工作区相对目录安全枚举文件树与大小（例如 @folder:src）",
        desc_en: "Safely enumerate a workspace subdirectory tree and file sizes (e.g. @folder:src)",
    },
    VirtualMentionSpec {
        token: "@url:",
        label_zh: "@url:<https://...> (抓取网页正文)",
        label_en: "@url:<https://...> (Fetch clean web page text)",
        desc_zh: "通过本地代理抓取并清洗指定 HTTP(S) 网页正文作为上下文",
        desc_en: "Fetch and clean an HTTP(S) web page into context (e.g. @url:https://...)",
    },
];

pub(crate) fn filter_virtual_mentions(query: &str) -> Vec<&'static VirtualMentionSpec> {
    let q = query.trim().trim_start_matches('@').to_lowercase();
    if q.is_empty() {
        return VIRTUAL_MENTIONS.iter().collect();
    }
    VIRTUAL_MENTIONS
        .iter()
        .filter(|spec| {
            let name = spec.token.trim_start_matches('@');
            name.contains(&q)
        })
        .collect()
}

pub(crate) fn extract_virtual_mentions_from_prompt(prompt: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    for spec in VIRTUAL_MENTIONS {
        if prompt
            .split_whitespace()
            .any(|tok| tok == spec.token || tok.trim_end_matches([',', '.', ':', ';']) == spec.token)
        {
            found.push(spec.token);
        }
    }
    found
}

pub(crate) fn extract_prefixed_mentions(prompt: &str, prefix: &str) -> Vec<String> {
    let mut results = Vec::new();
    for raw_tok in prompt.split_whitespace() {
        let Some(rest) = raw_tok.strip_prefix(prefix) else {
            continue;
        };
        let cleaned = rest.trim_end_matches([',', ';', ')', ']', '"', '\'']);
        if !cleaned.is_empty() && !results.iter().any(|existing| existing == cleaned) {
            results.push(cleaned.to_string());
        }
    }
    results
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: &'static str,
    pub file_path: String,
    pub line: usize,
}

fn parse_symbol_decl(trimmed: &str) -> Option<(&'static str, String)> {
    let mut s = trimmed;
    loop {
        if let Some(rest) = s.strip_prefix("pub(") {
            if let Some(close) = rest.find(')') {
                s = rest[close + 1..].trim_start();
                continue;
            }
        }
        let mut matched_prefix = false;
        for kw in ["pub ", "export ", "default ", "async "] {
            if let Some(rest) = s.strip_prefix(kw) {
                s = rest.trim_start();
                matched_prefix = true;
                break;
            }
        }
        if !matched_prefix {
            break;
        }
    }
    let (kind, rest) = ["fn ", "def ", "func ", "function "]
        .into_iter()
        .find_map(|kw| s.strip_prefix(kw).map(|r| ("fn", r)))
        .or_else(|| {
            ["struct ", "enum ", "trait ", "class ", "interface ", "type "]
                .into_iter()
                .find_map(|kw| s.strip_prefix(kw).map(|r| ("type", r)))
        })?;
    let name: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let first = name.chars().next()?;
    if first.is_ascii_alphabetic() || first == '_' {
        Some((kind, name))
    } else {
        None
    }
}

fn scan_file_symbols(rel_path: &str, content: &str, out: &mut Vec<WorkspaceSymbol>, limit: usize) {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go") {
        return;
    }
    for (idx, line) in content.lines().enumerate() {
        if out.len() >= limit {
            break;
        }
        let trimmed = line.trim_start();
        if let Some((kind, name)) = parse_symbol_decl(trimmed) {
            out.push(WorkspaceSymbol {
                name,
                kind,
                file_path: rel_path.to_string(),
                line: idx + 1,
            });
        }
    }
}

pub(crate) fn collect_workspace_symbols(workspace_dir: &Path, max_symbols: usize) -> Vec<WorkspaceSymbol> {
    let files = collect_workspace_files(workspace_dir, 400);
    let mut symbols = Vec::new();
    for rel in files {
        if symbols.len() >= max_symbols {
            break;
        }
        let full = workspace_dir.join(&rel);
        let Ok(meta) = std::fs::metadata(&full) else {
            continue;
        };
        if meta.len() > 256 * 1024 {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&full) {
            scan_file_symbols(&rel, &text, &mut symbols, max_symbols);
        }
    }
    symbols
}

pub(crate) fn merge_lsp_symbols(
    mut regex_syms: Vec<WorkspaceSymbol>,
    lsp_syms: &[pi_agent_core::lsp::LspSymbol],
    query: &str,
) -> Vec<WorkspaceSymbol> {
    let q = query.trim().to_lowercase();
    for sym in lsp_syms {
        if !q.is_empty() && !sym.name.to_lowercase().contains(&q) {
            continue;
        }
        let kind: &'static str = match sym.kind.as_str() {
            "fn" | "method" | "constructor" => "fn",
            "struct" | "class" | "enum" | "interface" | "type_param" => "type",
            _ => "sym",
        };
        let exists = regex_syms
            .iter()
            .any(|r| r.name == sym.name && r.file_path == sym.file && r.line == sym.line as usize);
        if !exists {
            regex_syms.push(WorkspaceSymbol {
                name: sym.name.clone(),
                kind,
                file_path: sym.file.clone(),
                line: sym.line as usize,
            });
        }
    }
    regex_syms
}

pub(crate) fn filter_workspace_symbols<'a>(
    symbols: &'a [WorkspaceSymbol],
    query: &str,
) -> Vec<&'a WorkspaceSymbol> {
    let q = query.trim().to_lowercase();
    let mut scored: Vec<(usize, &'a WorkspaceSymbol)> = symbols
        .iter()
        .filter_map(|sym| {
            let s = score_fuzzy_match(&sym.name, &q)?;
            Some((s, sym))
        })
        .collect();
    scored.sort_by(|(a_s, a), (b_s, b)| a_s.cmp(b_s).then_with(|| a.name.cmp(&b.name)));
    scored.into_iter().take(6).map(|(_, sym)| sym).collect()
}

pub(crate) fn resolve_symbol_mention_snippet(
    workspace_dir: &Path,
    file_path: &str,
    line: usize,
) -> Option<String> {
    let rel = crate::review::workspace_relative_path(workspace_dir, file_path)?;
    let full = workspace_dir.join(&rel);
    let text = std::fs::read_to_string(full).ok()?;
    let all_lines: Vec<&str> = text.lines().collect();
    if all_lines.is_empty() {
        return None;
    }
    let start = line.saturating_sub(2);
    let end = (line + 18).min(all_lines.len());
    let snippet = all_lines[start..end]
        .iter()
        .enumerate()
        .map(|(offset, l)| format!("{:>4} | {l}", start + offset + 1))
        .collect::<Vec<_>>()
        .join("\n");
    Some(format!("[Symbol context {rel}:L{line}]\n{snippet}"))
}

pub(crate) fn filter_workspace_files<'a>(files: &'a [String], query: &str) -> Vec<&'a str> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return files.iter().map(String::as_str).take(8).collect();
    }
    let mut scored: Vec<(usize, &'a str)> = files
        .iter()
        .filter_map(|path| {
            let basename = path.rsplit('/').next().unwrap_or(path.as_str());
            let base_score = score_fuzzy_match(basename, &normalized);
            let path_score = score_fuzzy_match(path, &normalized).map(|s| s + 50);
            let best = match (base_score, path_score) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => return None,
            };
            Some((best, path.as_str()))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| a.len().cmp(&b.len()))
            .then_with(|| a.cmp(b))
    });
    scored.into_iter().take(8).map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_active_mention_recognizes_skill_and_file_tokens() {
        assert_eq!(
            extract_active_mention("$"),
            Some(ActiveMention::Skill {
                token_start: 0,
                query: ""
            })
        );
        assert_eq!(
            extract_active_mention("analyze sales with $office"),
            Some(ActiveMention::Skill {
                token_start: 19,
                query: "office"
            })
        );
        assert_eq!(
            extract_active_mention("please inspect @src/main"),
            Some(ActiveMention::File {
                token_start: 15,
                query: "src/main"
            })
        );
        assert_eq!(
            extract_active_mention("line1\n@Cargo"),
            Some(ActiveMention::File {
                token_start: 6,
                query: "Cargo"
            })
        );

        // Mid-word or separated by whitespace or leading slash command should not trigger
        assert_eq!(extract_active_mention("user@example.com"), None);
        assert_eq!(extract_active_mention("foo$bar"), None);
        assert_eq!(extract_active_mention("$ git status"), None);
        assert_eq!(extract_active_mention("@foo bar"), None);
        assert_eq!(extract_active_mention("/help"), None);
    }

    #[test]
    fn strip_active_mention_preserves_preceding_text_cleanly() {
        assert_eq!(strip_active_mention("$office", 0), "");
        assert_eq!(strip_active_mention("check $office", 6), "check ");
        assert_eq!(strip_active_mention("hello   @main.rs", 8), "hello ");
    }

    #[test]
    fn filter_skills_ranks_prefix_matches_first() {
        let registry = pi_agent_core::SkillRegistry::with_builtin_skills();
        let results = filter_skills(registry.all(), "office");
        assert!(!results.is_empty());
        assert!(results.iter().all(|s| {
            s.id.to_lowercase().contains("office")
                || s.name.to_lowercase().contains("office")
                || s.name_en.to_lowercase().contains("office")
                || s.description.to_lowercase().contains("office")
                || s.description_en.to_lowercase().contains("office")
        }));
        assert!(results[0].id.starts_with("office"));
    }

    #[test]
    fn collect_and_filter_workspace_files_skips_ignored_and_prefers_basename() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]").unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(dir.path().join("src/main_helper.rs"), "").unwrap();
        std::fs::write(dir.path().join("target/ignored.rs"), "").unwrap();
        std::fs::write(dir.path().join(".git/config"), "").unwrap();

        let files = collect_workspace_files(dir.path(), 100);
        assert_eq!(
            files,
            vec!["Cargo.toml", "src/main.rs", "src/main_helper.rs"]
        );

        let matched = filter_workspace_files(&files, "main");
        assert_eq!(matched[0], "src/main.rs");
        assert!(matched.contains(&"src/main_helper.rs"));
    }

    #[test]
    fn filters_and_extracts_virtual_context_mentions() {
        assert_eq!(filter_virtual_mentions("").len(), 6);
        let hits = filter_virtual_mentions("term");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].token, "@terminal");
        let extracted =
            extract_virtual_mentions_from_prompt("Look at @diff, @terminal and @docs please");
        assert_eq!(extracted, vec!["@diff", "@terminal", "@docs"]);
    }

    #[test]
    fn collects_and_filters_workspace_symbols() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.rs"),
            "pub struct Runner {}\npub fn dispatch_task() {}\n",
        )
        .unwrap();
        let syms = collect_workspace_symbols(dir.path(), 50);
        assert!(syms.iter().any(|s| s.name == "Runner" && s.kind == "type"));
        assert!(syms.iter().any(|s| s.name == "dispatch_task" && s.kind == "fn"));
        let filtered = filter_workspace_symbols(&syms, "dispatch");
        assert_eq!(filtered[0].name, "dispatch_task");
    }
}
