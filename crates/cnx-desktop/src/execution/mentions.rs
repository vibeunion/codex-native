use super::*;

fn run_mention_command(
    cmd: &mut std::process::Command,
    label: &str,
    timeout_secs: u64,
) -> anyhow::Result<crate::file_browser::BoundedCommandOutput> {
    crate::file_browser::run_std_command_bounded(
        cmd,
        label,
        std::time::Duration::from_secs(timeout_secs),
        128 * 1024,
    )
}

impl PiDesktopApp {
    pub(super) fn prepare_mention_expansion_input(
        &self,
        session_id: &str,
        cx: &Context<Self>,
    ) -> MentionExpansionInput {
        let preview_url = self
            .dev_preview
            .inputs
            .as_ref()
            .map(|i| i.preview_url_input.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| self.dev_preview.dev_server.snapshot().detected_url);
        MentionExpansionInput {
            ws: self.session_workspace_dir(session_id),
            pinned_files: self.project_overrides.pinned_files.clone(),
            extra_agent_dirs: self.active_plugin_agent_dirs(),
            proxy: self.preferences.proxy.clone(),
            terminal_text: self
                .pty_manager
                .active_tab()
                .map(|tab| tab.tail_plain_text(80)),
            lsp_diags: self
                .ws_ops
                .lsp_manager
                .as_ref()
                .map(|m| m.cached_diagnostics_snapshot())
                .unwrap_or_default(),
            clipboard_text: cx.read_from_clipboard().and_then(|item| item.text()),
            dlp_config: cnx_runtime::dlp::DlpConfig {
                enabled: true,
                custom_patterns: self.preferences.dlp_custom_patterns.clone(),
            },
            browser_canvas_open: self.native_ui.browser_canvas.is_open(),
            browser_cdp_url: self.preferences.browser_cdp_url.clone(),
            preview_url,
            preview_console_errors: self.dev_preview.preview_console_errors.clone(),
            preview_failed_requests: self.dev_preview.preview_failed_requests.clone(),
        }
    }
}

pub(super) struct MentionExpansionInput {
    ws: PathBuf,
    pinned_files: Vec<String>,
    extra_agent_dirs: Vec<PathBuf>,
    proxy: cnx_runtime::ProxyConfig,
    terminal_text: Option<String>,
    lsp_diags: Vec<cnx_runtime::lsp::LspDiagnostic>,
    clipboard_text: Option<String>,
    dlp_config: cnx_runtime::dlp::DlpConfig,
    browser_canvas_open: bool,
    browser_cdp_url: String,
    preview_url: Option<String>,
    preview_console_errors: Vec<String>,
    preview_failed_requests: Vec<String>,
}

pub(super) fn prompt_needs_async_mention_expansion(prompt: &str, pinned_files: &[String]) -> bool {
    if !pinned_files.is_empty()
        || crate::workbench::mentions::prompt_requests_browser_focus(prompt)
        || crate::workbench::mentions::prompt_requests_computer_use(prompt)
    {
        return true;
    }
    const TRIGGERS: &[&str] = &[
        "@url:",
        "@doc:",
        "@sym:",
        "@agent:",
        "@diff",
        "@staged",
        "@branch",
        "@clipboard",
        "@commit",
        "@pr",
        "@issue",
        "@terminal",
        "@docs",
        "@problems",
        "@folder:",
    ];
    TRIGGERS.iter().any(|pat| prompt.contains(pat))
}

pub(super) async fn expand_virtual_mentions_async(
    input: MentionExpansionInput,
    prompt: String,
) -> String {
    let url_targets: Vec<String> =
        crate::workbench::mentions::extract_prefixed_mentions(&prompt, "@url:")
            .into_iter()
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .take(3)
            .collect();
    let docs_dir = cnx_runtime::default_docs_cache_dir();
    let proxy_for_urls = input.proxy.clone();
    let mut url_set = tokio::task::JoinSet::new();
    for url in url_targets {
        let cache_dir = docs_dir.clone();
        let proxy_cfg = proxy_for_urls.clone();
        url_set.spawn(async move {
            let res = tokio::time::timeout(
                std::time::Duration::from_secs(6),
                cnx_runtime::doc_cache::fetch_and_cache_doc(&url, None, &cache_dir, &proxy_cfg),
            )
            .await;
            (url, res)
        });
    }
    let want_chrome_probe = crate::workbench::mentions::prompt_requests_chrome_bridge(&prompt);
    let chrome_ep = if input.browser_cdp_url.trim().is_empty() {
        "http://127.0.0.1:9222".to_string()
    } else {
        input.browser_cdp_url.trim().to_string()
    };
    let chrome_probe_fut = async move {
        if !want_chrome_probe {
            return None;
        }
        Some((
            chrome_ep.clone(),
            tokio::time::timeout(
                std::time::Duration::from_millis(1200),
                cnx_runtime::probe_chrome_cdp(&chrome_ep),
            )
            .await,
        ))
    };
    let prompt_bg = prompt.clone();
    let sync_fut =
        tokio::task::spawn_blocking(move || expand_sync_virtual_mentions(input, &prompt_bg));
    let url_collect_fut = async move {
        let mut results = Vec::new();
        while let Some(joined) = url_set.join_next().await {
            if let Ok(item) = joined {
                results.push(item);
            }
        }
        results
    };
    let (url_results, sync_blocks_res, chrome_probe_res) =
        tokio::join!(url_collect_fut, sync_fut, chrome_probe_fut);
    let mut blocks = sync_blocks_res.unwrap_or_default();
    if let Some((ep, probe_outcome)) = chrome_probe_res {
        match probe_outcome {
            Ok(Ok(probe)) => {
                let tab_lines: Vec<String> = probe
                    .tabs
                    .iter()
                    .take(10)
                    .map(|t| format!("- {} (`{}`)", t.title, t.url))
                    .collect();
                blocks.push(format!(
                    "[@Chrome — Signed-in Chrome CDP Session Attached]:\n\
                     Browser: {} · Endpoint: `{ep}`\n\
                     Open tabs ({}):\n{}\n\
                     Routing hint: Call `browser` with `action=\"open\"`, `cdp_url=\"{ep}\"` (or `tabs`, `snapshot`, `console_log`, `network_log`, `perf_metrics`) to reuse signed-in cookies and active tabs directly.",
                    probe.browser_version,
                    probe.tabs.len(),
                    if tab_lines.is_empty() {
                        "- (no page tabs open)".to_string()
                    } else {
                        tab_lines.join("\n")
                    }
                ));
            }
            _ => {
                let launch_cmd = cnx_runtime::chrome_debug_launch_command(9222);
                blocks.push(format!(
                    "[@Chrome — Chrome Bridge Context]:\n\
                     No existing Chrome debug port responded at `{ep}` yet. The `browser` tool works immediately out-of-the-box using the managed profile (`action=\"open\"`), or you can launch a persistent signed-in bridge session via:\n\
                     `{launch_cmd}`"
                ));
            }
        }
    }

    for (url, fetched) in url_results {
        match fetched {
            Ok(Ok(entry)) => {
                let excerpt =
                    cnx_runtime::doc_cache::load_cached_doc_text(&docs_dir, &entry.slug, 6000)
                        .unwrap_or_default();
                blocks.push(format!(
                    "[@url:{} — {}]:\n```text\n{}\n```",
                    url,
                    entry.title,
                    excerpt.trim()
                ));
            }
            Ok(Err(err)) => {
                blocks.push(format!("[@url:{} — Fetch failed: {}]", url, err));
            }
            Err(_) => {
                blocks.push(format!("[@url:{} — Fetch timed out after 6s]", url));
            }
        }
    }

    if blocks.is_empty() {
        prompt
    } else {
        format!("{prompt}\n\n---\n{}", blocks.join("\n\n"))
    }
}

fn expand_sync_virtual_mentions(input: MentionExpansionInput, prompt: &str) -> Vec<String> {
    let ws = &input.ws;
    let mut blocks = Vec::new();

    if !input.pinned_files.is_empty() {
        let mut pin_parts = Vec::new();
        let max_chars = 12_000usize;
        for (idx, rel) in input.pinned_files.iter().enumerate() {
            if idx >= 8 {
                pin_parts.push(format!(
                    "#### ({} omitted)\n{}",
                    input.pinned_files.len() - idx,
                    "Pinned context is limited to the first 8 files per turn."
                ));
                break;
            }
            let Some(safe) = crate::review::workspace_relative_path(ws, rel) else {
                pin_parts.push(format!(
                    "#### `{rel}`\n(unreadable: path outside workspace)"
                ));
                continue;
            };
            match crate::file_browser::read_preview_file(ws, &safe, max_chars + 512) {
                Ok(content) => {
                    let total_chars = content.chars().count();
                    let snippet: String = content.chars().take(max_chars).collect();
                    let trunc = if total_chars > max_chars {
                        format!("\n[truncated at {max_chars} of {total_chars} chars]")
                    } else {
                        String::new()
                    };
                    pin_parts.push(format!(
                        "#### `{safe}` (workspace: `{}`)\n```\n{}{}\n```",
                        ws.display(),
                        snippet.trim(),
                        trunc
                    ));
                }
                Err(err) => {
                    pin_parts.push(format!("#### `{safe}`\n(read failed: {err})"));
                }
            }
        }
        if !pin_parts.is_empty() {
            blocks.push(format!(
                "[Pinned Context Files]:\n{}",
                pin_parts.join("\n\n")
            ));
        }
    }

    let docs_dir = cnx_runtime::default_docs_cache_dir();
    let home = cnx_runtime::workspace_context::user_home_dir();
    let need_agents = prompt.contains("@agent:");
    let subagents = if need_agents {
        cnx_runtime::workspace_context::discover_subagent_profiles_with_extra_dirs(
            ws,
            home.as_deref(),
            &input.extra_agent_dirs,
        )
        .0
    } else {
        Vec::new()
    };
    for tok in prompt.split_whitespace() {
        let clean_tok = tok.trim_end_matches([',', '.', ':', ';']);
        if let Some(slug) = clean_tok.strip_prefix("@doc:") {
            let slug = slug.trim();
            if !slug.is_empty() {
                let block = match cnx_runtime::KnowledgeIndex::open_in_cache_dir(&docs_dir) {
                    Ok(idx) => {
                        let hits = idx.search_fts(prompt, Some(slug), None, Some(ws), 4);
                        if !hits.is_empty() {
                            let formatted: Vec<String> = hits
                                .into_iter()
                                .map(|h| {
                                    format!(
                                        "#### {} (chunk_id={}, `{}`)\n```markdown\n{}\n```",
                                        if h.heading_path.is_empty() {
                                            h.source_title
                                        } else {
                                            format!("{} · {}", h.source_title, h.heading_path)
                                        },
                                        h.chunk_id,
                                        h.doc_path,
                                        h.snippet.trim()
                                    )
                                })
                                .collect();
                            format!(
                                "[@doc:{slug} — Matched Reference Doc Sections (call `kb_read_section` with `chunk_id` or `kb_search` with `source=\"{slug}\"` for deeper sections)]:\n{}",
                                formatted.join("\n\n")
                            )
                        } else {
                            match idx.load_source_text(slug, Some(ws), 6000) {
                                Ok(doc_text) => format!(
                                    "[@doc:{slug} — Reference Doc Excerpt (use `kb_search` / `kb_read_section` for targeted chapters)]:\n```markdown\n{}\n```",
                                    doc_text.trim()
                                ),
                                Err(err) => format!("[@doc:{slug} unavailable: {err}]"),
                            }
                        }
                    }
                    Err(err) => format!("[@doc:{slug} unavailable: {err}]"),
                };
                blocks.push(block);
            }
        } else if let Some(sym_spec) = clean_tok.strip_prefix("@sym:") {
            let mut parts = sym_spec.splitn(3, ':');
            if let (Some(fpath), Some(line_str)) = (parts.next(), parts.next()) {
                if let Ok(line_num) = line_str.parse::<usize>() {
                    if let Some(snippet) =
                        crate::workbench::mentions::resolve_symbol_mention_snippet(
                            ws, fpath, line_num,
                        )
                    {
                        blocks.push(snippet);
                    }
                }
            }
        } else if let Some(agent_name) = clean_tok.strip_prefix("@agent:") {
            if let Some(profile) = subagents
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(agent_name.trim()))
            {
                let tools_line = profile
                    .tools
                    .as_ref()
                    .map(|t| format!("\nAllowed tools: {}", t.join(", ")))
                    .unwrap_or_default();
                blocks.push(format!(
                    "[@agent:{} — Subagent Profile Instructions]:{}\n{}",
                    profile.name, tools_line, profile.system_prompt
                ));
            }
        }
    }

    let found = crate::workbench::mentions::extract_virtual_mentions_from_prompt(prompt);
    for tok in found {
        match tok {
            "@diff" => {
                let mut cmd = std::process::Command::new("git");
                cnx_protocol::hide_std_console_window(&mut cmd);
                cmd.args(["diff", "HEAD"]).current_dir(ws);
                let diff_out = run_mention_command(&mut cmd, "git diff", 5)
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_default();
                let snippet: String = diff_out.chars().take(8000).collect();
                blocks.push(format!(
                    "[@diff — Workspace Git Diff]:\n```diff\n{}\n```",
                    if snippet.trim().is_empty() {
                        "(working tree clean)"
                    } else {
                        snippet.trim()
                    }
                ));
            }
            "@staged" => {
                let mut cmd = std::process::Command::new("git");
                cnx_protocol::hide_std_console_window(&mut cmd);
                cmd.args(["diff", "--cached"]).current_dir(ws);
                let diff_out = run_mention_command(&mut cmd, "git diff --cached", 5)
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_default();
                let snippet: String = diff_out.chars().take(8000).collect();
                blocks.push(format!(
                    "[@staged — Staged Git Diff]:\n```diff\n{}\n```",
                    if snippet.trim().is_empty() {
                        "(no staged changes)"
                    } else {
                        snippet.trim()
                    }
                ));
            }
            "@branch" => {
                let mut status_cmd = std::process::Command::new("git");
                cnx_protocol::hide_std_console_window(&mut status_cmd);
                status_cmd.args(["status", "-sb"]).current_dir(ws);
                let status_out = run_mention_command(&mut status_cmd, "git status", 5)
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                let mut commits_cmd = std::process::Command::new("git");
                cnx_protocol::hide_std_console_window(&mut commits_cmd);
                commits_cmd
                    .args(["log", "-n", "12", "--oneline"])
                    .current_dir(ws);
                let commits_out = run_mention_command(&mut commits_cmd, "git log", 5)
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                let mut stat_cmd = std::process::Command::new("git");
                cnx_protocol::hide_std_console_window(&mut stat_cmd);
                stat_cmd
                    .args(["diff", "--stat", "HEAD~5..HEAD"])
                    .current_dir(ws);
                let stat_out = run_mention_command(&mut stat_cmd, "git diff --stat", 5)
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                let combined = format!(
                    "Status:\n{status_out}\n\nRecent commits:\n{commits_out}{}",
                    if stat_out.is_empty() {
                        String::new()
                    } else {
                        format!("\n\nDiff stat (HEAD~5..HEAD):\n{stat_out}")
                    }
                );
                let snippet: String = combined.chars().take(6000).collect();
                blocks.push(format!(
                    "[@branch — Branch & Sync Summary]:\n```text\n{}\n```",
                    snippet.trim()
                ));
            }
            "@clipboard" => {
                let body = input
                    .clipboard_text
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|raw| {
                        let (clean, report) =
                            cnx_runtime::dlp::redact_outbound_text(raw, &input.dlp_config);
                        let clipped: String = clean.chars().take(6000).collect();
                        if report.count > 0 {
                            format!(
                                "[@clipboard — Clipboard Text ({} secret(s) redacted)]:\n```text\n{}\n```",
                                report.count, clipped
                            )
                        } else {
                            format!("[@clipboard — Clipboard Text]:\n```text\n{}\n```", clipped)
                        }
                    })
                    .unwrap_or_else(|| "[@clipboard — Clipboard is empty]".into());
                blocks.push(body);
            }
            "@commit" => {
                let mut cmd = std::process::Command::new("git");
                cnx_protocol::hide_std_console_window(&mut cmd);
                cmd.args(["log", "-n", "8", "--stat"]).current_dir(ws);
                let log_out = run_mention_command(&mut cmd, "git log", 5)
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_default();
                let snippet: String = log_out.chars().take(6000).collect();
                blocks.push(format!(
                    "[@commit — Recent Commits]:\n```text\n{}\n```",
                    snippet.trim()
                ));
            }
            "@pr" => {
                let summary = crate::github::list_open_prs(ws, &input.proxy)
                    .map(|prs| {
                        prs.into_iter()
                            .take(5)
                            .map(|p| {
                                format!(
                                    "- #{} {} ({} -> {}, {})",
                                    p.number, p.title, p.head_ref, p.base_ref, p.checks_summary
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_else(|e| format!("(gh pr unavailable: {e})"));
                blocks.push(format!("[@pr — Open GitHub PRs]:\n{summary}"));
            }
            "@issue" => {
                let summary = crate::github::list_open_issues(ws, &input.proxy)
                    .map(|issues| {
                        issues
                            .into_iter()
                            .take(5)
                            .map(|i| format!("- #{} {} ({})", i.number, i.title, i.author))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_else(|e| format!("(gh issue unavailable: {e})"));
                blocks.push(format!("[@issue — Open GitHub Issues]:\n{summary}"));
            }
            "@terminal" => {
                let term_text = input
                    .terminal_text
                    .clone()
                    .unwrap_or_else(|| "(no active PTY terminal output)".into());
                blocks.push(format!(
                    "[@terminal — Recent PTY Output]:\n```text\n{term_text}\n```"
                ));
            }
            "@docs" => {
                let entries = cnx_runtime::list_cached_docs_for_workspace(&docs_dir, Some(ws));
                if entries.is_empty() {
                    blocks.push(
                        "[@docs — No indexed Reference Docs or Repo Wiki yet; import URLs/PDF/Office/MD in Settings -> Agent Capabilities (`/docs`) or run `/wiki refresh`]"
                            .into(),
                    );
                } else if let Ok(idx) = cnx_runtime::KnowledgeIndex::open_in_cache_dir(&docs_dir) {
                    let hits = idx.search_fts(prompt, None, None, Some(ws), 5);
                    if !hits.is_empty() {
                        let parts: Vec<String> = hits
                            .into_iter()
                            .map(|h| {
                                format!(
                                    "#### @doc:{} · {} (chunk_id={}, `{}`)\n```markdown\n{}\n```",
                                    h.source_slug,
                                    if h.heading_path.is_empty() {
                                        h.source_title
                                    } else {
                                        h.heading_path
                                    },
                                    h.chunk_id,
                                    h.doc_path,
                                    h.snippet.trim()
                                )
                            })
                            .collect();
                        blocks.push(format!(
                            "[@docs — Top FTS5 Reference Docs & Repo Wiki Hits (use `kb_search` / `kb_read_section` for additional sections)]:\n{}",
                            parts.join("\n\n")
                        ));
                    } else {
                        let catalog: Vec<String> = entries
                            .into_iter()
                            .take(8)
                            .map(|e| {
                                format!(
                                    "- `@doc:{}` [{} · {}] — {} ({} docs, {} chunks)",
                                    e.slug,
                                    e.kind_badge(),
                                    e.scope,
                                    e.title,
                                    e.doc_count,
                                    e.chunk_count
                                )
                            })
                            .collect();
                        blocks.push(format!(
                            "[@docs — Indexed Reference Docs & Repo Wiki Catalog (call `kb_search` with focused keywords to retrieve exact chapters)]:\n{}",
                            catalog.join("\n")
                        ));
                    }
                }
            }
            "@problems" => {
                if input.lsp_diags.is_empty() {
                    blocks.push(
                        "[@problems — Cached LSP Diagnostics]: (no active errors/warnings cached)"
                            .into(),
                    );
                } else {
                    let summary: Vec<String> = input
                        .lsp_diags
                        .iter()
                        .take(40)
                        .map(|d| {
                            format!(
                                "- [{}] {}:{}:{}: {}",
                                d.severity, d.file, d.line, d.col, d.message
                            )
                        })
                        .collect();
                    blocks.push(format!(
                        "[@problems — Cached LSP Diagnostics ({} shown)]:\n{}",
                        summary.len(),
                        summary.join("\n")
                    ));
                }
            }
            "@browser" => {
                let url_info = input
                    .preview_url
                    .as_deref()
                    .unwrap_or("(no active preview URL detected; start dev server or pass URL to `browser` tool)");
                let mut lines = vec![
                    format!("Pure-GPUI Browser Canvas open: {}", input.browser_canvas_open),
                    format!("Active Preview / DevServer URL: {url_info}"),
                    "Routing hint: Use the `browser` tool to navigate, inspect DOM/accessibility snapshots, click, fill forms, and verify flows end-to-end.".to_string(),
                ];
                if !input.preview_console_errors.is_empty() {
                    let errs: Vec<String> = input
                        .preview_console_errors
                        .iter()
                        .rev()
                        .take(10)
                        .cloned()
                        .collect();
                    lines.push(format!(
                        "Recent Browser Console Errors:\n- {}",
                        errs.join("\n- ")
                    ));
                }
                if !input.preview_failed_requests.is_empty() {
                    let reqs: Vec<String> = input
                        .preview_failed_requests
                        .iter()
                        .rev()
                        .take(10)
                        .cloned()
                        .collect();
                    lines.push(format!(
                        "Recent Failed Network Requests:\n- {}",
                        reqs.join("\n- ")
                    ));
                }
                blocks.push(format!(
                    "[@Browser — Built-in Browser & Live Preview Context]:\n{}",
                    lines.join("\n")
                ));
            }
            "@computer" => {
                blocks.push(
                    "[@Computer — Native Desktop Computer Use Enabled]:\n\
                     Use the `desktop` tool to inspect and drive native apps. Prefer `ui_tree` and window-targeted `screenshot` (`app=...`, `annotate=true`) together with `background: true` on `click`, `type_text`, and `hotkey` so the user's physical mouse cursor and foreground window focus remain undisturbed."
                        .to_string(),
                );
            }
            _ => {}
        }
    }

    for app_name in crate::workbench::mentions::extract_targeted_desktop_apps(prompt) {
        blocks.push(format!(
            "[@app:{app_name} — Targeted Background Desktop Application]:\n\
             Target desktop application `{app_name}` using the `desktop` tool with `app: \"{app_name}\"` and `background: true` (inspect via `ui_tree(app=\"{app_name}\")` or `screenshot(app=\"{app_name}\", annotate=true)`, then act via `click`/`type_text`/`hotkey` with `background: true` without stealing foreground focus)."
        ));
    }

    for raw_folder in crate::workbench::mentions::extract_prefixed_mentions(prompt, "@folder:")
        .into_iter()
        .take(4)
    {
        if let Some(rel) = crate::review::workspace_relative_path(ws, &raw_folder) {
            let target_dir = ws.join(&rel);
            let is_symlink = std::fs::symlink_metadata(&target_dir)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if !is_symlink && target_dir.is_dir() {
                if let (Ok(canon_ws), Ok(canon_target)) = (
                    std::fs::canonicalize(ws),
                    std::fs::canonicalize(&target_dir),
                ) {
                    if canon_target.starts_with(&canon_ws) {
                        let listing = collect_bounded_folder_listing(&canon_target, &canon_ws, 120);
                        blocks.push(format!(
                            "[@folder:{} — Workspace Directory Listing ({} item(s))]:\n```text\n{}\n```",
                            rel,
                            listing.len(),
                            if listing.is_empty() {
                                "(empty directory)".to_string()
                            } else {
                                listing.join("\n")
                            }
                        ));
                    }
                }
            }
        }
    }

    for cref in crate::workbench::mentions::extract_targeted_commit_refs(prompt) {
        let mut cmd = std::process::Command::new("git");
        cnx_protocol::hide_std_console_window(&mut cmd);
        cmd.args(["show", "--stat", "--patch", &cref, "--"])
            .current_dir(ws);
        let out = run_mention_command(&mut cmd, "git show", 5);
        match out {
            Ok(o) if o.status.success() => {
                let text = String::from_utf8_lossy(&o.stdout);
                let snippet: String = text.chars().take(6000).collect();
                blocks.push(format!(
                    "[@commit:{cref} — Targeted Commit Patch]:\n```diff\n{}\n```",
                    snippet.trim()
                ));
            }
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                blocks.push(format!(
                    "[@commit:{cref} — Unavailable: {}]",
                    if err.is_empty() {
                        "git show failed".into()
                    } else {
                        err
                    }
                ));
            }
            Err(err) => {
                blocks.push(format!("[@commit:{cref} — Unavailable: {err}]"));
            }
        }
    }

    for pr_num in crate::workbench::mentions::extract_targeted_pr_numbers(prompt) {
        let num_str = pr_num.to_string();
        let mut view_cmd = std::process::Command::new("gh");
        cnx_protocol::hide_std_console_window(&mut view_cmd);
        view_cmd
            .args([
                "pr",
                "view",
                &num_str,
                "--json",
                "title,state,author,baseRefName,headRefName,body,comments",
            ])
            .current_dir(ws);
        input.proxy.apply_to_command(&mut view_cmd);
        let mut diff_cmd = std::process::Command::new("gh");
        cnx_protocol::hide_std_console_window(&mut diff_cmd);
        diff_cmd.args(["pr", "diff", &num_str]).current_dir(ws);
        input.proxy.apply_to_command(&mut diff_cmd);
        let view_txt = match run_mention_command(&mut view_cmd, "gh pr view", 10) {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
            Ok(o) => format!(
                "(gh pr view error: {})",
                String::from_utf8_lossy(&o.stderr).trim()
            ),
            Err(e) => format!("(gh pr unavailable: {e})"),
        };
        let diff_txt = match run_mention_command(&mut diff_cmd, "gh pr diff", 10) {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .chars()
                .take(3600)
                .collect::<String>(),
            _ => String::new(),
        };
        let mut combined = view_txt.chars().take(2400).collect::<String>();
        if !diff_txt.trim().is_empty() {
            combined.push_str("\n\n```diff\n");
            combined.push_str(diff_txt.trim());
            combined.push_str("\n```");
        }
        blocks.push(format!(
            "[@pr:#{pr_num} — Targeted PR Context]:\n{}",
            combined.trim()
        ));
    }

    for issue_num in crate::workbench::mentions::extract_targeted_issue_numbers(prompt) {
        let num_str = issue_num.to_string();
        let mut view_cmd = std::process::Command::new("gh");
        cnx_protocol::hide_std_console_window(&mut view_cmd);
        view_cmd
            .args([
                "issue",
                "view",
                &num_str,
                "--json",
                "title,state,author,labels,body,comments",
            ])
            .current_dir(ws);
        input.proxy.apply_to_command(&mut view_cmd);
        let summary = match run_mention_command(&mut view_cmd, "gh issue view", 10) {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .chars()
                .take(6000)
                .collect::<String>(),
            Ok(o) => format!(
                "(gh issue view error: {})",
                String::from_utf8_lossy(&o.stderr).trim()
            ),
            Err(e) => format!("(gh issue unavailable: {e})"),
        };
        blocks.push(format!(
            "[@issue:#{issue_num} — Targeted Issue Context]:\n```json\n{}\n```",
            summary.trim()
        ));
    }

    blocks
}

fn collect_bounded_folder_listing(
    target_dir: &std::path::Path,
    workspace_root: &std::path::Path,
    max_entries: usize,
) -> Vec<String> {
    const MAX_FOLDER_DEPTH: usize = 6;
    let canon_ws =
        std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let Ok(root_meta) = std::fs::symlink_metadata(target_dir) else {
        return Vec::new();
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Vec::new();
    }
    let Ok(canon_target) = std::fs::canonicalize(target_dir) else {
        return Vec::new();
    };
    if !canon_target.starts_with(&canon_ws) {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut stack = vec![(canon_target, 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_FOLDER_DEPTH {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).collect();
        children.sort();
        for p in children {
            if out.len() >= max_entries {
                return out;
            }
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(name, ".git" | "target" | "node_modules" | ".next" | "dist") {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let rel = p
                .strip_prefix(&canon_ws)
                .or_else(|_| p.strip_prefix(workspace_root))
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if meta.is_dir() {
                out.push(format!("{rel}/"));
                if depth < MAX_FOLDER_DEPTH {
                    stack.push((p, depth + 1));
                }
            } else if meta.is_file() {
                out.push(format!("{rel} ({} B)", meta.len()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::collect_bounded_folder_listing;

    #[cfg(unix)]
    #[test]
    fn folder_listing_skips_symlinks_and_escapes() {
        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "top_secret").unwrap();
        let src_dir = ws.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("main.rs"), "fn main() {}").unwrap();
        std::os::unix::fs::symlink(outside.path(), src_dir.join("escape_dir")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            src_dir.join("escape.txt"),
        )
        .unwrap();

        let listing = collect_bounded_folder_listing(&src_dir, ws.path(), 50);
        assert!(listing.iter().any(|l| l.starts_with("src/main.rs")));
        assert!(!listing.iter().any(|l| l.contains("escape_dir")));
        assert!(!listing.iter().any(|l| l.contains("escape.txt")));
        assert!(!listing.iter().any(|l| l.contains("secret.txt")));
    }
}
