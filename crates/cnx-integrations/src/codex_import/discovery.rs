use anyhow::Result;
use rusqlite::Connection;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

const MAX_GLOBAL_STATE_JSON_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ROLLOUT_HEADER_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ROLLOUT_WALK_DEPTH: usize = 8;
const MAX_ROLLOUT_FILES: usize = 50_000;

use cnx_protocol::session::{extract_codex_content_text, parse_timestamp_ms};

use super::paths::{
    discover_candidate_codex_homes, find_latest_versioned_sqlite, normalize_project_key,
    open_sqlite_readonly, project_display_name, table_columns, table_exists,
};
use super::{
    CodexDiscovery, DiscoveredCodexProject, DiscoveredCodexThread, WorkspaceCodexAutoSummary,
};

pub fn discover_for_workspace(
    workspace: &Path,
    existing_codex_ids: &HashSet<String>,
) -> Option<WorkspaceCodexAutoSummary> {
    discover_for_workspace_with_aliases(workspace, &[], existing_codex_ids)
}

pub fn summarize_discovery_with_aliases(
    discovery: CodexDiscovery,
    candidate_homes: Vec<PathBuf>,
    workspace: &Path,
    alias_roots: &[PathBuf],
    existing_codex_ids: &HashSet<String>,
) -> WorkspaceCodexAutoSummary {
    let mut workspace_keys = HashSet::new();
    workspace_keys.insert(normalize_project_key(workspace));
    for alias in alias_roots {
        workspace_keys.insert(normalize_project_key(alias));
    }
    let mut workspace_total_active = 0usize;
    let mut workspace_unimported_active = 0usize;
    let mut total_active_threads = 0usize;
    for thread in &discovery.threads {
        if thread.is_subagent || thread.is_exec || thread.archived {
            continue;
        }
        total_active_threads += 1;
        if workspace_keys.contains(&normalize_project_key(&thread.project_root)) {
            workspace_total_active += 1;
            if !existing_codex_ids.contains(&thread.id) {
                workspace_unimported_active += 1;
            }
        }
    }
    WorkspaceCodexAutoSummary {
        codex_home: discovery.codex_home.clone(),
        candidate_homes,
        workspace_unimported_active,
        workspace_total_active,
        total_projects: discovery.projects.len(),
        total_active_threads,
        discovery,
    }
}

pub fn discover_for_workspace_with_aliases(
    workspace: &Path,
    alias_roots: &[PathBuf],
    existing_codex_ids: &HashSet<String>,
) -> Option<WorkspaceCodexAutoSummary> {
    let candidates = discover_candidate_codex_homes();
    if candidates.is_empty() {
        return None;
    }
    let mut best_discovery: Option<CodexDiscovery> = None;
    for candidate in &candidates {
        if let Ok(discovery) = discover_codex_home(candidate) {
            if !discovery.threads.is_empty() || best_discovery.is_none() {
                best_discovery = Some(discovery);
                if best_discovery
                    .as_ref()
                    .is_some_and(|d| !d.threads.is_empty())
                {
                    break;
                }
            }
        }
    }
    let discovery = best_discovery?;
    Some(summarize_discovery_with_aliases(
        discovery,
        candidates,
        workspace,
        alias_roots,
        existing_codex_ids,
    ))
}

#[derive(Clone, Default)]
struct ProjectSeed {
    codex_project_id: Option<String>,
    name: Option<String>,
    root_path: PathBuf,
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_bracket) = rest.find('[') {
        out.push_str(&rest[..open_bracket]);
        let after_bracket = &rest[open_bracket + 1..];
        if let Some(mid) = after_bracket.find("](") {
            let label = &after_bracket[..mid];
            let after_paren = &after_bracket[mid + 2..];
            if !label.contains('\n') && !label.contains('[') {
                if let Some(close_paren) = after_paren.find(')') {
                    let url = &after_paren[..close_paren];
                    if !url.contains('\n') && !label.trim().is_empty() {
                        out.push_str(label.trim());
                        rest = &after_paren[close_paren + 1..];
                        continue;
                    }
                }
            }
        }
        out.push('[');
        rest = after_bracket;
    }
    out.push_str(rest);
    out
}

fn strip_markdown_line_prefix(mut line: &str) -> &str {
    line = line.trim();
    loop {
        let trimmed = line.trim_start_matches('#');
        if trimmed.len() < line.len()
            && (trimmed.is_empty() || trimmed.starts_with(char::is_whitespace))
        {
            line = trimmed.trim_start();
            continue;
        }
        if let Some(rest) = line
            .strip_prefix("> ")
            .or_else(|| line.strip_prefix("- "))
            .or_else(|| line.strip_prefix("* "))
        {
            line = rest.trim_start();
            continue;
        }
        break;
    }
    line
}

fn is_wrapper_open_tag(trimmed: &str) -> Option<&'static str> {
    if trimmed.starts_with("<environment_context>") {
        Some("</environment_context>")
    } else if trimmed.starts_with("<permissions") {
        Some("</permissions")
    } else if trimmed.starts_with("<INSTRUCTIONS>") {
        Some("</INSTRUCTIONS>")
    } else if trimmed.starts_with("<collaboration_mode>") {
        Some("</collaboration_mode>")
    } else if trimmed.starts_with("<user_instructions>") {
        Some("</user_instructions>")
    } else {
        None
    }
}

fn format_cleaned_line(line: &str) -> Option<String> {
    let unlinked = strip_markdown_links(line);
    let stripped = strip_markdown_line_prefix(&unlinked);
    let collapsed: String = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut chars = collapsed.chars();
    let prefix: String = chars.by_ref().take(60).collect();
    if chars.next().is_some() {
        Some(format!("{prefix}…"))
    } else {
        Some(prefix)
    }
}

pub(super) fn clean_title(raw: &str) -> Option<String> {
    let mut in_wrapper_end: Option<&'static str> = None;
    let mut in_fence = false;
    let mut in_files_preamble = false;
    let mut first_meaningful: Option<String> = None;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if let Some(end_tag) = in_wrapper_end {
            if trimmed.contains(end_tag) {
                in_wrapper_end = None;
            }
            continue;
        }
        if let Some(end_tag) = is_wrapper_open_tag(trimmed) {
            if !trimmed.contains(end_tag) {
                in_wrapper_end = Some(end_tag);
            }
            continue;
        }
        if trimmed.starts_with("</") && trimmed.ends_with('>') {
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if trimmed.eq_ignore_ascii_case("# Files mentioned by the user:") {
            in_files_preamble = true;
            continue;
        }
        if in_files_preamble {
            if in_fence || trimmed.starts_with("## ") || trimmed.starts_with("##\t") {
                if first_meaningful.is_none() && trimmed.starts_with("## ") {
                    first_meaningful = format_cleaned_line(trimmed);
                }
                continue;
            }
            if let Some(candidate) = format_cleaned_line(trimmed) {
                return Some(candidate);
            }
            continue;
        }
        if in_fence {
            if first_meaningful.is_none() {
                first_meaningful = format_cleaned_line(trimmed);
            }
            continue;
        }
        if let Some(candidate) = format_cleaned_line(trimmed) {
            return Some(candidate);
        }
    }

    first_meaningful
}

pub fn discover_codex_home(codex_home: &Path) -> Result<CodexDiscovery> {
    anyhow::ensure!(
        codex_home.is_dir(),
        "Codex directory does not exist: {}",
        codex_home.display()
    );

    let state_db_path = find_latest_versioned_sqlite(codex_home, "state");
    let history_db_path = find_latest_versioned_sqlite(codex_home, "thread_history");
    let mut warnings = Vec::new();
    let mut project_seeds_by_key: HashMap<PathBuf, ProjectSeed> = HashMap::new();
    let mut project_root_by_codex_id: HashMap<String, PathBuf> = HashMap::new();
    let mut threads_by_id: HashMap<String, DiscoveredCodexThread> = HashMap::new();

    let index_titles = load_session_index_titles(codex_home);

    if let Some(ref state_path) = state_db_path {
        match open_sqlite_readonly(state_path) {
            Ok(conn) => {
                load_state_projects(
                    &conn,
                    &mut project_seeds_by_key,
                    &mut project_root_by_codex_id,
                    &mut warnings,
                );
                load_state_threads(
                    &conn,
                    &project_root_by_codex_id,
                    &index_titles,
                    &mut project_seeds_by_key,
                    &mut threads_by_id,
                    &mut warnings,
                );
            }
            Err(error) => {
                warnings.push(format!("Could not read {}: {error}", state_path.display()));
            }
        }
    }

    load_global_state_projects(codex_home, &mut project_seeds_by_key);
    load_rollout_fallback_threads(
        codex_home,
        &index_titles,
        &mut project_seeds_by_key,
        &mut threads_by_id,
        &mut warnings,
    );

    let mut threads: Vec<DiscoveredCodexThread> = threads_by_id.into_values().collect();
    threads.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut key_cache: HashMap<PathBuf, PathBuf> = HashMap::new();
    let mut active_counts: HashMap<PathBuf, usize> = HashMap::new();
    let mut archived_counts: HashMap<PathBuf, usize> = HashMap::new();
    let mut latest_by_key: HashMap<PathBuf, i64> = HashMap::new();
    for thread in &threads {
        if thread.is_subagent || thread.is_exec {
            continue;
        }
        let key = key_cache
            .entry(thread.project_root.clone())
            .or_insert_with(|| normalize_project_key(&thread.project_root))
            .clone();
        if thread.archived {
            *archived_counts.entry(key.clone()).or_default() += 1;
        } else {
            *active_counts.entry(key.clone()).or_default() += 1;
        }
        latest_by_key
            .entry(key)
            .and_modify(|ts| *ts = (*ts).max(thread.updated_at_ms))
            .or_insert(thread.updated_at_ms);
    }

    let mut projects: Vec<DiscoveredCodexProject> = project_seeds_by_key
        .into_iter()
        .map(|(key, seed)| {
            let exists_on_disk = seed.root_path.is_dir();
            let active_session_count = active_counts.get(&key).copied().unwrap_or(0);
            let archived_session_count = archived_counts.get(&key).copied().unwrap_or(0);
            let latest_updated_at_ms = latest_by_key.get(&key).copied().unwrap_or(0);
            let name = seed
                .name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| project_display_name(&seed.root_path));
            let id = seed
                .codex_project_id
                .clone()
                .unwrap_or_else(|| key.to_string_lossy().into_owned());
            DiscoveredCodexProject {
                id,
                codex_project_id: seed.codex_project_id,
                name,
                root_path: seed.root_path,
                exists_on_disk,
                active_session_count,
                archived_session_count,
                latest_updated_at_ms,
            }
        })
        .collect();

    projects.sort_by(|a, b| {
        b.exists_on_disk
            .cmp(&a.exists_on_disk)
            .then_with(|| b.latest_updated_at_ms.cmp(&a.latest_updated_at_ms))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(CodexDiscovery {
        codex_home: codex_home.to_path_buf(),
        state_db_path,
        history_db_path,
        projects,
        threads,
        warnings,
    })
}

fn upsert_project_seed(
    seeds: &mut HashMap<PathBuf, ProjectSeed>,
    root_path: PathBuf,
    name: Option<String>,
    codex_project_id: Option<String>,
) -> PathBuf {
    let key = normalize_project_key(&root_path);
    let entry = seeds.entry(key).or_insert_with(|| ProjectSeed {
        codex_project_id: None,
        name: None,
        root_path: root_path.clone(),
    });
    if entry.name.is_none() {
        entry.name = name.filter(|n| !n.trim().is_empty());
    }
    if entry.codex_project_id.is_none() {
        entry.codex_project_id = codex_project_id.filter(|id| !id.trim().is_empty());
    }
    entry.root_path.clone()
}

fn load_state_projects(
    conn: &Connection,
    seeds: &mut HashMap<PathBuf, ProjectSeed>,
    project_root_by_codex_id: &mut HashMap<String, PathBuf>,
    warnings: &mut Vec<String>,
) {
    if !table_exists(conn, "projects") || !table_exists(conn, "project_roots") {
        return;
    }
    let sql = "SELECT p.id, p.name, pr.path
               FROM projects p
               JOIN project_roots pr ON p.id = pr.project_id
               ORDER BY p.position ASC, pr.position ASC";
    let mut stmt = match conn.prepare(sql) {
        Ok(stmt) => stmt,
        Err(error) => {
            warnings.push(format!("Could not query Codex projects: {error}"));
            return;
        }
    };
    let rows = match stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    }) {
        Ok(rows) => rows,
        Err(error) => {
            warnings.push(format!("Could not read Codex projects: {error}"));
            return;
        }
    };
    for row in rows.flatten() {
        let (project_id, name, path_str) = row;
        let trimmed = path_str.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        let stored_root = upsert_project_seed(seeds, path, Some(name), Some(project_id.clone()));
        project_root_by_codex_id
            .entry(project_id)
            .or_insert(stored_root);
    }
}

fn load_state_threads(
    conn: &Connection,
    project_root_by_codex_id: &HashMap<String, PathBuf>,
    index_titles: &HashMap<String, String>,
    seeds: &mut HashMap<PathBuf, ProjectSeed>,
    threads_by_id: &mut HashMap<String, DiscoveredCodexThread>,
    warnings: &mut Vec<String>,
) {
    if !table_exists(conn, "threads") {
        return;
    }
    let cols = table_columns(conn, "threads");
    let col_or_null = |name: &str, default_expr: &str| -> String {
        if cols.contains(name) {
            name.to_string()
        } else {
            default_expr.to_string()
        }
    };
    let sql = format!(
        "SELECT id, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {} FROM threads",
        col_or_null("rollout_path", "''"),
        col_or_null("created_at", "0"),
        col_or_null("created_at_ms", "NULL"),
        col_or_null("updated_at", "0"),
        col_or_null("updated_at_ms", "NULL"),
        col_or_null("source", "''"),
        col_or_null("cwd", "''"),
        col_or_null("title", "''"),
        col_or_null("name", "NULL"),
        col_or_null("preview", "''"),
        col_or_null("first_user_message", "''"),
        col_or_null("archived", "0"),
        col_or_null("history_mode", "'legacy'"),
        col_or_null("project_id", "NULL"),
        col_or_null("git_branch", "NULL"),
        col_or_null("attached_thread_parent_id", "NULL"),
        col_or_null("model_provider", "NULL"),
        col_or_null("model", "NULL"),
        col_or_null("creator_account_id", "NULL"),
        col_or_null("originator", "NULL"),
    );
    let mut stmt = match conn.prepare(&sql) {
        Ok(stmt) => stmt,
        Err(error) => {
            warnings.push(format!("Could not query Codex threads: {error}"));
            return;
        }
    };
    let rows = match stmt.query_map([], |row| {
        Ok((
            (
                row.get::<_, String>(0)?,
                row.get::<_, String>(1).unwrap_or_default(),
                row.get::<_, i64>(2).unwrap_or(0),
                row.get::<_, Option<i64>>(3).unwrap_or(None),
                row.get::<_, i64>(4).unwrap_or(0),
                row.get::<_, Option<i64>>(5).unwrap_or(None),
                row.get::<_, String>(6).unwrap_or_default(),
                row.get::<_, String>(7).unwrap_or_default(),
                row.get::<_, String>(8).unwrap_or_default(),
                row.get::<_, Option<String>>(9).unwrap_or(None),
                row.get::<_, String>(10).unwrap_or_default(),
                row.get::<_, String>(11).unwrap_or_default(),
            ),
            (
                row.get::<_, i64>(12).unwrap_or(0) != 0,
                row.get::<_, String>(13).unwrap_or_else(|_| "legacy".into()),
                row.get::<_, Option<String>>(14).unwrap_or(None),
                row.get::<_, Option<String>>(15).unwrap_or(None),
                row.get::<_, Option<String>>(16).unwrap_or(None),
                row.get::<_, Option<String>>(17).unwrap_or(None),
                row.get::<_, Option<String>>(18).unwrap_or(None),
                row.get::<_, Option<String>>(19).unwrap_or(None),
                row.get::<_, Option<String>>(20).unwrap_or(None),
            ),
        ))
    }) {
        Ok(rows) => rows,
        Err(error) => {
            warnings.push(format!("Could not read Codex threads: {error}"));
            return;
        }
    };

    for row in rows.flatten() {
        let (
            (
                id,
                rollout_path_str,
                created_at_s,
                created_at_ms,
                updated_at_s,
                updated_at_ms,
                source,
                cwd_str,
                title_raw,
                name_raw,
                preview_raw,
                first_user_raw,
            ),
            (
                archived,
                history_mode,
                project_id,
                git_branch,
                attached_parent_id,
                model_provider,
                model,
                creator_account_id,
                originator,
            ),
        ) = row;

        let resolved_root = project_id
            .as_ref()
            .and_then(|pid| project_root_by_codex_id.get(pid).cloned())
            .or_else(|| {
                let trimmed = cwd_str.trim();
                (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
            });
        let Some(project_root) = resolved_root else {
            continue;
        };
        let cwd = if cwd_str.trim().is_empty() {
            project_root.clone()
        } else {
            PathBuf::from(cwd_str.trim())
        };
        let project_root = upsert_project_seed(seeds, project_root, None, project_id.clone());

        let created_ms = created_at_ms
            .filter(|ms| *ms > 0)
            .unwrap_or_else(|| created_at_s.saturating_mul(1000));
        let updated_ms = updated_at_ms
            .filter(|ms| *ms > 0)
            .unwrap_or_else(|| updated_at_s.saturating_mul(1000))
            .max(created_ms);

        let is_subagent = attached_parent_id
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
            || source.contains("subagent");
        let is_exec = source.trim().eq_ignore_ascii_case("exec")
            || originator
                .as_deref()
                .is_some_and(|o| o.trim().eq_ignore_ascii_case("codex_exec"));

        let title = name_raw
            .as_deref()
            .and_then(clean_title)
            .or_else(|| index_titles.get(&id).cloned())
            .or_else(|| clean_title(&title_raw))
            .or_else(|| clean_title(&preview_raw))
            .or_else(|| clean_title(&first_user_raw))
            .unwrap_or_else(|| "Imported Codex session".into());

        let rollout_path =
            (!rollout_path_str.trim().is_empty()).then(|| PathBuf::from(rollout_path_str.trim()));

        threads_by_id.insert(
            id.clone(),
            DiscoveredCodexThread {
                id,
                project_id,
                project_root,
                title,
                cwd,
                created_at_ms: created_ms,
                updated_at_ms: updated_ms,
                archived,
                is_subagent,
                is_exec,
                source,
                history_mode,
                rollout_path,
                git_branch: git_branch.filter(|b| !b.trim().is_empty()),
                model_provider: model_provider.filter(|p| !p.trim().is_empty()),
                model: model.filter(|m| !m.trim().is_empty()),
                creator_account_id: creator_account_id.filter(|a| !a.trim().is_empty()),
            },
        );
    }
}

fn read_json_bounded(path: &Path, max_bytes: u64) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn load_global_state_projects(codex_home: &Path, seeds: &mut HashMap<PathBuf, ProjectSeed>) {
    let json_path = codex_home.join(".codex-global-state.json");
    if let Ok(meta) = fs::symlink_metadata(&json_path) {
        if !meta.file_type().is_symlink() {
            if let Some(raw) = read_json_bounded(&json_path, MAX_GLOBAL_STATE_JSON_BYTES) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    extract_roots_from_global_map(&map, seeds);
                }
            }
        }
    }

    let sqlite_path = codex_home.join(".codex-global-state.sqlite");
    if sqlite_path.is_file() {
        if let Ok(conn) = open_sqlite_readonly(&sqlite_path) {
            if table_exists(&conn, "settings") {
                if let Ok(mut stmt) = conn.prepare("SELECT key, value FROM settings") {
                    if let Ok(rows) = stmt.query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    }) {
                        let mut map = serde_json::Map::new();
                        for (k, v) in rows.flatten() {
                            if let Ok(parsed) = serde_json::from_str::<Value>(&v) {
                                map.insert(k, parsed);
                            }
                        }
                        extract_roots_from_global_map(&map, seeds);
                    }
                }
            }
        }
    }
}

fn extract_roots_from_global_map(
    map: &serde_json::Map<String, Value>,
    seeds: &mut HashMap<PathBuf, ProjectSeed>,
) {
    for key in [
        "electron-owner-value:electron-saved-workspace-roots:signed-out",
        "electron-owner-value:active-workspace-roots:signed-out",
        "electron-saved-workspace-roots",
        "active-workspace-roots",
    ] {
        if let Some(Value::Array(items)) = map.get(key) {
            for item in items {
                if let Some(path_str) = item.as_str() {
                    let trimmed = path_str.trim();
                    if !trimmed.is_empty() {
                        upsert_project_seed(seeds, PathBuf::from(trimmed), None, None);
                    }
                }
            }
        }
    }
    if let Some(Value::Object(local_projects)) = map.get("local-projects") {
        for (id, entry) in local_projects {
            if let Some(path_str) = entry
                .get("path")
                .or_else(|| entry.get("root"))
                .and_then(Value::as_str)
            {
                let trimmed = path_str.trim();
                if !trimmed.is_empty() {
                    let name = entry
                        .get("name")
                        .or_else(|| entry.get("label"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    upsert_project_seed(seeds, PathBuf::from(trimmed), name, Some(id.clone()));
                }
            }
        }
    }
}

fn load_session_index_titles(codex_home: &Path) -> HashMap<String, String> {
    let mut titles = HashMap::new();
    let index_path = codex_home.join("session_index.jsonl");
    let Ok(file) = fs::File::open(index_path) else {
        return titles;
    };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            if let (Some(id), Some(name)) = (
                val.get("id").and_then(Value::as_str),
                val.get("thread_name")
                    .or_else(|| val.get("title"))
                    .and_then(Value::as_str),
            ) {
                if let Some(clean) = clean_title(name) {
                    titles.insert(id.to_string(), clean);
                }
            }
        }
    }
    titles
}

fn collect_jsonl_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_ROLLOUT_WALK_DEPTH || out.len() >= MAX_ROLLOUT_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_ROLLOUT_FILES {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            collect_jsonl_files(&path, depth + 1, out);
        } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(path);
        }
    }
}

pub(super) fn find_matching_thread_id(
    stem: &str,
    threads_by_id: &HashMap<String, DiscoveredCodexThread>,
) -> Option<String> {
    if threads_by_id.contains_key(stem) {
        return Some(stem.to_string());
    }
    for (idx, _) in stem.match_indices('-') {
        let suffix = &stem[idx + 1..];
        if !suffix.is_empty() && threads_by_id.contains_key(suffix) {
            return Some(suffix.to_string());
        }
    }
    None
}

fn load_rollout_fallback_threads(
    codex_home: &Path,
    index_titles: &HashMap<String, String>,
    seeds: &mut HashMap<PathBuf, ProjectSeed>,
    threads_by_id: &mut HashMap<String, DiscoveredCodexThread>,
    warnings: &mut Vec<String>,
) {
    let known_rollout_paths: HashSet<PathBuf> = threads_by_id
        .values()
        .filter_map(|t| t.rollout_path.clone())
        .collect();
    for (dir_name, archived) in [("sessions", false), ("archived_sessions", true)] {
        let dir = codex_home.join(dir_name);
        if !dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_jsonl_files(&dir, 0, &mut files);
        for path in files {
            if known_rollout_paths.contains(&path) {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                // Codex rollout files usually end with the thread UUID (e.g. rollout-2026-...-<id>.jsonl).
                if let Some(matched_id) = find_matching_thread_id(stem, threads_by_id) {
                    if let Some(existing) = threads_by_id.get_mut(&matched_id) {
                        if existing.rollout_path.is_none() {
                            existing.rollout_path = Some(path);
                        }
                    }
                    continue;
                }
            }
            match inspect_rollout_header(&path) {
                Ok(Some(meta)) => {
                    if let Some(existing) = threads_by_id.get_mut(&meta.id) {
                        if existing.rollout_path.is_none() {
                            existing.rollout_path = Some(path);
                        }
                        continue;
                    }
                    let root = upsert_project_seed(seeds, meta.cwd.clone(), None, None);
                    let title = index_titles
                        .get(&meta.id)
                        .cloned()
                        .or(meta.first_user_title)
                        .unwrap_or_else(|| "Imported Codex session".into());
                    let is_subagent = meta.source.contains("subagent");
                    let is_exec = meta.source.trim().eq_ignore_ascii_case("exec");
                    threads_by_id.insert(
                        meta.id.clone(),
                        DiscoveredCodexThread {
                            id: meta.id,
                            project_id: None,
                            project_root: root,
                            title,
                            cwd: meta.cwd,
                            created_at_ms: meta.timestamp_ms,
                            updated_at_ms: meta.timestamp_ms,
                            archived,
                            is_subagent,
                            is_exec,
                            source: meta.source,
                            history_mode: "legacy".into(),
                            rollout_path: Some(path),
                            git_branch: None,
                            model_provider: None,
                            model: None,
                            creator_account_id: None,
                        },
                    );
                }
                Ok(None) => {}
                Err(error) => {
                    warnings.push(format!("Could not inspect {}: {error}", path.display()));
                }
            }
        }
    }
}

struct RolloutMeta {
    id: String,
    cwd: PathBuf,
    timestamp_ms: i64,
    source: String,
    first_user_title: Option<String>,
}

fn inspect_rollout_header(path: &Path) -> Result<Option<RolloutMeta>> {
    let file = fs::File::open(path)?;
    let reader = BufReader::new(file.take(MAX_ROLLOUT_HEADER_BYTES));
    let mut id: Option<String> = None;
    let mut cwd: Option<PathBuf> = None;
    let mut timestamp_ms: Option<i64> = None;
    let mut source = String::from("cli");
    let mut first_user_title: Option<String> = None;

    for (idx, line) in reader.lines().enumerate() {
        if idx >= 40 || (id.is_some() && cwd.is_some() && first_user_title.is_some()) {
            break;
        }
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if timestamp_ms.is_none() {
            timestamp_ms = val.get("timestamp").and_then(parse_timestamp_ms);
        }
        match val.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                if let Some(payload) = val.get("payload") {
                    if id.is_none() {
                        id = payload
                            .get("id")
                            .or_else(|| payload.get("session_id"))
                            .and_then(Value::as_str)
                            .map(str::to_string);
                    }
                    if cwd.is_none() {
                        cwd = payload
                            .get("cwd")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from);
                    }
                    if timestamp_ms.is_none() {
                        timestamp_ms = payload.get("timestamp").and_then(parse_timestamp_ms);
                    }
                    if let Some(src) = payload.get("source") {
                        source = src
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| src.to_string());
                    }
                }
            }
            Some("response_item") if first_user_title.is_none() => {
                if let Some(payload) = val.get("payload") {
                    if payload.get("type").and_then(Value::as_str) == Some("message")
                        && payload.get("role").and_then(Value::as_str) == Some("user")
                    {
                        let text = extract_codex_content_text(payload.get("content"));
                        let trimmed_text = text.trim_start();
                        if !trimmed_text.starts_with("<environment_context>")
                            && !trimmed_text.starts_with("<permissions")
                            && !trimmed_text.starts_with("<INSTRUCTIONS>")
                        {
                            first_user_title = clean_title(&text);
                        }
                    }
                }
            }
            Some("event_msg") if first_user_title.is_none() => {
                if let Some(payload) = val.get("payload") {
                    if payload.get("type").and_then(Value::as_str) == Some("user_message") {
                        if let Some(text) = payload
                            .get("message")
                            .or_else(|| payload.get("text"))
                            .and_then(Value::as_str)
                        {
                            first_user_title = clean_title(text);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let (Some(id), Some(cwd)) = (id, cwd) else {
        return Ok(None);
    };
    Ok(Some(RolloutMeta {
        id,
        cwd,
        timestamp_ms: timestamp_ms.unwrap_or(0),
        source,
        first_user_title,
    }))
}
