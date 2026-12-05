use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use crate::{
    session::{extract_codex_content_text, parse_timestamp_ms, Session},
    types::{EngineKind, Message, SessionSource, ToolCall},
};

#[derive(Debug, Clone, Default)]
pub struct CodexImportOptions {
    pub include_archived: bool,
    pub include_subagents: bool,
    pub max_sessions_per_project: Option<usize>,
    pub keep_raw_events: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredCodexProject {
    pub id: String,
    pub codex_project_id: Option<String>,
    pub name: String,
    pub root_path: PathBuf,
    pub exists_on_disk: bool,
    pub active_session_count: usize,
    pub archived_session_count: usize,
    pub latest_updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredCodexThread {
    pub id: String,
    pub project_id: Option<String>,
    pub project_root: PathBuf,
    pub title: String,
    pub cwd: PathBuf,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub archived: bool,
    pub is_subagent: bool,
    pub source: String,
    pub history_mode: String,
    pub rollout_path: Option<PathBuf>,
    pub git_branch: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CodexDiscovery {
    pub codex_home: PathBuf,
    pub state_db_path: Option<PathBuf>,
    pub history_db_path: Option<PathBuf>,
    pub projects: Vec<DiscoveredCodexProject>,
    pub threads: Vec<DiscoveredCodexThread>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ImportedCodexSession {
    pub project_root: PathBuf,
    pub session: Session,
}

#[derive(Debug, Default)]
pub struct CodexBatchImportResult {
    pub sessions: Vec<ImportedCodexSession>,
    pub project_roots: Vec<(PathBuf, String, Option<String>)>,
    pub warnings: Vec<String>,
    pub failed_threads: Vec<(String, String)>,
}

pub fn default_codex_home() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("CODEX_HOME") {
        let path = PathBuf::from(explicit);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .map(|home| home.join(".codex"))
}

pub fn normalize_project_key(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !clean.pop() {
                    clean.push(component.as_os_str());
                }
            }
            other => clean.push(other.as_os_str()),
        }
    }
    clean
}

fn find_latest_versioned_sqlite(codex_home: &Path, prefix: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(codex_home).ok()?;
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(rest) = name.strip_prefix(&format!("{prefix}_")) else {
            continue;
        };
        let Some(version_str) = rest.strip_suffix(".sqlite") else {
            continue;
        };
        if version_str.is_empty() || !version_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(version) = version_str.parse::<u64>() {
            if best.as_ref().is_none_or(|(prev, _)| version > *prev) {
                best = Some((version, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

fn open_sqlite_readonly(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if let Ok(conn) = Connection::open_with_flags(path, flags) {
        let _ = conn.busy_timeout(Duration::from_secs(2));
        if conn.query_row("SELECT 1", [], |_| Ok(())).is_ok() {
            return Ok(conn);
        }
    }

    let abs = path
        .canonicalize()
        .unwrap_or_else(|_| normalize_project_key(path));
    let mut url = url::Url::from_file_path(&abs).map_err(|()| {
        anyhow::anyhow!("Cannot convert SQLite path to file URI: {}", abs.display())
    })?;
    url.set_query(Some("mode=ro&immutable=1"));
    let conn = Connection::open_with_flags(
        url.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| {
        format!(
            "Failed to open SQLite database read-only: {}",
            path.display()
        )
    })?;
    conn.query_row("SELECT 1", [], |_| Ok(()))
        .with_context(|| format!("Failed to query SQLite database: {}", path.display()))?;
    Ok(conn)
}

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info({table})");
    if let Ok(mut stmt) = conn.prepare(&sql) {
        if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) {
            for col in rows.flatten() {
                cols.insert(col);
            }
        }
    }
    cols
}

fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
        [table],
        |_| Ok(()),
    )
    .is_ok()
}

#[derive(Clone, Default)]
struct ProjectSeed {
    codex_project_id: Option<String>,
    name: Option<String>,
    root_path: PathBuf,
}

fn clean_title(raw: &str) -> Option<String> {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut chars = collapsed.chars();
    let prefix: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        Some(format!("{prefix}…"))
    } else {
        Some(prefix)
    }
}

fn project_display_name(path: &Path) -> String {
    path.file_name()
        .filter(|name| !name.is_empty())
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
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

    let mut active_counts: HashMap<PathBuf, usize> = HashMap::new();
    let mut archived_counts: HashMap<PathBuf, usize> = HashMap::new();
    let mut latest_by_key: HashMap<PathBuf, i64> = HashMap::new();
    for thread in &threads {
        if thread.is_subagent {
            continue;
        }
        let key = normalize_project_key(&thread.project_root);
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
        "SELECT id, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {} FROM threads",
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
            row.get::<_, i64>(12).unwrap_or(0) != 0,
            row.get::<_, String>(13).unwrap_or_else(|_| "legacy".into()),
            row.get::<_, Option<String>>(14).unwrap_or(None),
            row.get::<_, Option<String>>(15).unwrap_or(None),
            row.get::<_, Option<String>>(16).unwrap_or(None),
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
            archived,
            history_mode,
            project_id,
            git_branch,
            attached_parent_id,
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

        let title = name_raw
            .as_deref()
            .and_then(clean_title)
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
                source,
                history_mode,
                rollout_path,
                git_branch: git_branch.filter(|b| !b.trim().is_empty()),
            },
        );
    }
}

fn load_global_state_projects(codex_home: &Path, seeds: &mut HashMap<PathBuf, ProjectSeed>) {
    let json_path = codex_home.join(".codex-global-state.json");
    if let Ok(raw) = fs::read_to_string(&json_path) {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
            extract_roots_from_global_map(&map, seeds);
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

fn collect_jsonl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_jsonl_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(path);
        }
    }
}

fn load_rollout_fallback_threads(
    codex_home: &Path,
    seeds: &mut HashMap<PathBuf, ProjectSeed>,
    threads_by_id: &mut HashMap<String, DiscoveredCodexThread>,
    warnings: &mut Vec<String>,
) {
    let index_titles = load_session_index_titles(codex_home);
    for (dir_name, archived) in [("sessions", false), ("archived_sessions", true)] {
        let dir = codex_home.join(dir_name);
        if !dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_jsonl_files(&dir, &mut files);
        for path in files {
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
                            source: meta.source,
                            history_mode: "legacy".into(),
                            rollout_path: Some(path),
                            git_branch: None,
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
    let reader = BufReader::new(file);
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

pub fn load_codex_session(
    discovery: &CodexDiscovery,
    thread: &DiscoveredCodexThread,
    keep_raw_events: bool,
) -> Result<Session> {
    let history_conn = discovery
        .history_db_path
        .as_deref()
        .and_then(|path| open_sqlite_readonly(path).ok());
    load_codex_session_with_conn(history_conn.as_ref(), thread, keep_raw_events)
}

fn load_codex_session_with_conn(
    history_conn: Option<&Connection>,
    thread: &DiscoveredCodexThread,
    keep_raw_events: bool,
) -> Result<Session> {
    let mut session = Session::new(thread.id.clone(), thread.title.clone());
    session.engine = EngineKind::CodexCompatible;
    session.source = SessionSource::CodexDesktop;
    session.codex_thread_id = Some(thread.id.clone());

    if let Some(conn) = history_conn {
        if table_exists(conn, "thread_items") {
            let mut stmt = conn.prepare(
                "SELECT item_type, item_json, created_at_ms
                 FROM thread_items
                 WHERE thread_id = ?1
                 ORDER BY rollout_ordinal ASC",
            )?;
            let rows = stmt.query_map([&thread.id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2).unwrap_or(0),
                ))
            })?;
            for row in rows {
                let (item_type, item_json, created_at_ms) = row?;
                if let Ok(val) = serde_json::from_str::<Value>(&item_json) {
                    append_thread_item_messages(
                        &mut session.messages,
                        &item_type,
                        &val,
                        created_at_ms,
                    );
                }
            }
        }
    }

    if session.messages.is_empty() {
        if let Some(ref rollout_path) = thread.rollout_path {
            if rollout_path.is_file() {
                let raw = fs::read_to_string(rollout_path).with_context(|| {
                    format!("Failed to read rollout file {}", rollout_path.display())
                })?;
                let mut parsed = Session::import_codex_json_with_options(&raw, keep_raw_events)?;
                parsed.id = thread.id.clone();
                parsed.codex_thread_id = Some(thread.id.clone());
                if !thread.title.trim().is_empty() && thread.title != "Imported Codex session" {
                    parsed.title = thread.title.clone();
                }
                if thread.created_at_ms > 0 {
                    parsed.created_at = thread.created_at_ms;
                }
                if thread.updated_at_ms > 0 {
                    parsed.updated_at = thread.updated_at_ms;
                }
                return Ok(parsed);
            }
        }
    }

    if thread.created_at_ms > 0 {
        session.created_at = thread.created_at_ms;
    }
    if thread.updated_at_ms > 0 {
        session.updated_at = thread.updated_at_ms;
    }
    Ok(session)
}

fn append_thread_item_messages(
    messages: &mut Vec<Message>,
    item_type: &str,
    val: &Value,
    created_at_ms: i64,
) {
    let apply_ts = |mut msg: Message| -> Message {
        if created_at_ms > 0 {
            msg.timestamp = created_at_ms;
        }
        msg
    };
    let item_id = val
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("item-{created_at_ms}"));

    match item_type {
        "userMessage" => {
            let text = extract_codex_content_text(val.get("content"));
            if !text.trim().is_empty() {
                messages.push(apply_ts(Message::user(text)));
            }
        }
        "agentMessage" => {
            let text = val.get("text").and_then(Value::as_str).unwrap_or_default();
            if !text.trim().is_empty() {
                messages.push(apply_ts(Message::assistant(text)));
            }
        }
        "reasoning" => {
            let mut text = extract_codex_content_text(val.get("summary"));
            if text.trim().is_empty() {
                text = extract_codex_content_text(val.get("content"));
            }
            if !text.trim().is_empty() {
                let mut msg = Message::assistant("");
                msg.reasoning = Some(text);
                messages.push(apply_ts(msg));
            }
        }
        "commandExecution" => {
            let command = val
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let cwd = val.get("cwd").and_then(Value::as_str).unwrap_or_default();
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: "bash".into(),
                arguments: json!({ "command": command, "cwd": cwd }),
            }]);
            messages.push(apply_ts(call_msg));

            let output = val
                .get("aggregatedOutput")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let exit_code = val.get("exitCode").and_then(Value::as_i64);
            let status = val
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let is_error = exit_code.is_some_and(|code| code != 0) || status == "failed";
            messages.push(apply_ts(Message::tool_result(
                item_id, "bash", output, is_error,
            )));
        }
        "fileChange" => {
            let changes = val.get("changes").and_then(Value::as_array);
            let paths: Vec<String> = changes
                .into_iter()
                .flatten()
                .filter_map(|c| c.get("path").and_then(Value::as_str).map(str::to_string))
                .collect();
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: "apply_patch".into(),
                arguments: json!({ "files": paths }),
            }]);
            messages.push(apply_ts(call_msg));

            let summary = changes
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    let path = c.get("path").and_then(Value::as_str)?;
                    let diff = c.get("diff").and_then(Value::as_str).unwrap_or_default();
                    if diff.is_empty() {
                        Some(path.to_string())
                    } else {
                        Some(format!("{path}\n{diff}"))
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            let status = val
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            messages.push(apply_ts(Message::tool_result(
                item_id,
                "apply_patch",
                summary,
                status == "failed",
            )));
        }
        "webSearch" => {
            let query = val
                .get("query")
                .or_else(|| val.get("action").and_then(|a| a.get("query")))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: "web_search".into(),
                arguments: json!({ "query": query }),
            }]);
            messages.push(apply_ts(call_msg));
            if let Some(results) = val.get("results").filter(|r| !r.is_null()) {
                let output = serde_json::to_string_pretty(results).unwrap_or_default();
                messages.push(apply_ts(Message::tool_result(
                    item_id,
                    "web_search",
                    output,
                    false,
                )));
            }
        }
        "mcpToolCall" => {
            let server = val.get("server").and_then(Value::as_str).unwrap_or("mcp");
            let tool = val.get("tool").and_then(Value::as_str).unwrap_or("call");
            let name = format!("{server}:{tool}");
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: name.clone(),
                arguments: val.get("arguments").cloned().unwrap_or_else(|| json!({})),
            }]);
            messages.push(apply_ts(call_msg));

            let has_error = val.get("error").is_some_and(|e| !e.is_null())
                || val.get("status").and_then(Value::as_str) == Some("failed");
            let output = if let Some(err) = val.get("error").filter(|e| !e.is_null()) {
                err.to_string()
            } else {
                extract_codex_content_text(val.get("result").and_then(|r| r.get("content")))
            };
            messages.push(apply_ts(Message::tool_result(
                item_id, name, output, has_error,
            )));
        }
        "dynamicToolCall" => {
            let ns = val
                .get("namespace")
                .and_then(Value::as_str)
                .unwrap_or("tool");
            let tool = val.get("tool").and_then(Value::as_str).unwrap_or("call");
            let name = format!("{ns}:{tool}");
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: name.clone(),
                arguments: val.get("arguments").cloned().unwrap_or_else(|| json!({})),
            }]);
            messages.push(apply_ts(call_msg));

            let output = extract_codex_content_text(val.get("contentItems"));
            let is_error = val.get("success").and_then(Value::as_bool) == Some(false)
                || val.get("status").and_then(Value::as_str) == Some("failed");
            messages.push(apply_ts(Message::tool_result(
                item_id, name, output, is_error,
            )));
        }
        "collabAgentToolCall" => {
            let tool = val
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or("subagent");
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: tool.to_string(),
                arguments: json!({
                    "prompt": val.get("prompt").cloned().unwrap_or(Value::Null),
                    "receivers": val.get("receiverThreadIds").cloned().unwrap_or_else(|| json!([])),
                }),
            }]);
            messages.push(apply_ts(call_msg));

            let status = val
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            messages.push(apply_ts(Message::tool_result(
                item_id,
                tool,
                status,
                status == "failed",
            )));
        }
        "imageView" => {
            let path = val.get("path").and_then(Value::as_str).unwrap_or_default();
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: "view_image".into(),
                arguments: json!({ "path": path }),
            }]);
            messages.push(apply_ts(call_msg));
            messages.push(apply_ts(Message::tool_result(
                item_id,
                "view_image",
                path,
                false,
            )));
        }
        _ => {}
    }
}

pub fn load_codex_batch(
    discovery: &CodexDiscovery,
    selected_roots: &HashSet<PathBuf>,
    options: &CodexImportOptions,
) -> CodexBatchImportResult {
    let mut result = CodexBatchImportResult::default();
    let normalized_selected: HashSet<PathBuf> = selected_roots
        .iter()
        .map(|p| normalize_project_key(p))
        .collect();

    for project in &discovery.projects {
        if normalized_selected.contains(&normalize_project_key(&project.root_path)) {
            result.project_roots.push((
                project.root_path.clone(),
                project.name.clone(),
                project.codex_project_id.clone(),
            ));
        }
    }

    let history_conn = match discovery.history_db_path.as_deref() {
        Some(path) => match open_sqlite_readonly(path) {
            Ok(conn) => Some(conn),
            Err(error) => {
                result
                    .warnings
                    .push(format!("Could not open {}: {error}", path.display()));
                None
            }
        },
        None => None,
    };

    let mut per_project: HashMap<PathBuf, Vec<&DiscoveredCodexThread>> = HashMap::new();
    for thread in &discovery.threads {
        if !options.include_archived && thread.archived {
            continue;
        }
        if !options.include_subagents && thread.is_subagent {
            continue;
        }
        let key = normalize_project_key(&thread.project_root);
        if !normalized_selected.contains(&key) {
            continue;
        }
        per_project.entry(key).or_default().push(thread);
    }

    for (_, mut threads) in per_project {
        threads.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        if let Some(limit) = options.max_sessions_per_project {
            threads.truncate(limit);
        }
        for thread in threads {
            match load_codex_session_with_conn(
                history_conn.as_ref(),
                thread,
                options.keep_raw_events,
            ) {
                Ok(session) => {
                    if session.messages.is_empty() {
                        result.warnings.push(format!(
                            "Skipped empty Codex session {} (no SQLite items or rollout file found)",
                            thread.id
                        ));
                        continue;
                    }
                    result.sessions.push(ImportedCodexSession {
                        project_root: thread.project_root.clone(),
                        session,
                    });
                }
                Err(error) => {
                    result
                        .failed_threads
                        .push((thread.id.clone(), format!("{error:#}")));
                }
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Role;

    fn create_sqlite_db(path: &Path, sql: &str) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(sql).unwrap();
    }

    #[test]
    fn discovers_projects_threads_and_loads_paginated_and_legacy_sessions() {
        let temp = tempfile::tempdir().unwrap();
        let codex_home = temp.path().join(".codex");
        fs::create_dir_all(&codex_home).unwrap();

        let proj_alpha = temp.path().join("alpha");
        let proj_beta = temp.path().join("beta");
        let proj_extra = temp.path().join("extra");
        let proj_missing = temp.path().join("deleted-proj");
        fs::create_dir_all(&proj_alpha).unwrap();
        fs::create_dir_all(&proj_beta).unwrap();
        fs::create_dir_all(&proj_extra).unwrap();

        // Older state_3.sqlite must be ignored in favor of state_5.sqlite.
        create_sqlite_db(
            &codex_home.join("state_3.sqlite"),
            "CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT, position INTEGER);
             CREATE TABLE project_roots (project_id TEXT, position INTEGER, path TEXT);
             CREATE TABLE threads (id TEXT PRIMARY KEY, cwd TEXT, title TEXT);",
        );

        let state5 = codex_home.join("state_5.sqlite");
        create_sqlite_db(
            &state5,
            "CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT NOT NULL, position INTEGER NOT NULL);
             CREATE TABLE project_roots (project_id TEXT NOT NULL, position INTEGER NOT NULL, path TEXT NOT NULL);
             CREATE TABLE threads (
                 id TEXT PRIMARY KEY,
                 rollout_path TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 created_at_ms INTEGER,
                 updated_at_ms INTEGER,
                 source TEXT NOT NULL,
                 cwd TEXT NOT NULL,
                 title TEXT NOT NULL,
                 name TEXT,
                 preview TEXT NOT NULL DEFAULT '',
                 first_user_message TEXT NOT NULL DEFAULT '',
                 archived INTEGER NOT NULL DEFAULT 0,
                 history_mode TEXT NOT NULL DEFAULT 'legacy',
                 project_id TEXT,
                 git_branch TEXT,
                 attached_thread_parent_id TEXT
             );",
        );
        {
            let conn = Connection::open(&state5).unwrap();
            conn.execute(
                "INSERT INTO projects (id, name, position) VALUES (?1, ?2, 0)",
                ["proj-alpha", "Alpha Project"],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO project_roots (project_id, position, path) VALUES (?1, 0, ?2)",
                ["proj-alpha", proj_alpha.to_str().unwrap()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO projects (id, name, position) VALUES (?1, ?2, 1)",
                ["proj-missing", "Missing Project"],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO project_roots (project_id, position, path) VALUES (?1, 0, ?2)",
                ["proj-missing", proj_missing.to_str().unwrap()],
            )
            .unwrap();

            // Active paginated thread
            conn.execute(
                "INSERT INTO threads (id, rollout_path, created_at, updated_at, created_at_ms, updated_at_ms, source, cwd, title, archived, history_mode, project_id)
                 VALUES (?1, '', 100, 200, 100000, 200000, 'vscode', ?2, 'Paginated Task', 0, 'paginated', 'proj-alpha')",
                ["thread-paginated", proj_alpha.to_str().unwrap()],
            )
            .unwrap();
            // Archived thread
            conn.execute(
                "INSERT INTO threads (id, rollout_path, created_at, updated_at, created_at_ms, updated_at_ms, source, cwd, title, archived, history_mode, project_id)
                 VALUES (?1, '', 50, 150, 50000, 150000, 'vscode', ?2, 'Archived Task', 1, 'paginated', 'proj-alpha')",
                ["thread-archived", proj_alpha.to_str().unwrap()],
            )
            .unwrap();
            // Subagent thread (excluded by default)
            conn.execute(
                "INSERT INTO threads (id, rollout_path, created_at, updated_at, source, cwd, title, archived, history_mode, project_id, attached_thread_parent_id)
                 VALUES ('thread-sub', '', 110, 210, '{\"subagent\":{}}', ?1, 'Subagent Task', 0, 'paginated', 'proj-alpha', 'thread-paginated')",
                [proj_alpha.to_str().unwrap()],
            )
            .unwrap();
        }

        // thread_history_1.sqlite with paginated items
        let history1 = codex_home.join("thread_history_1.sqlite");
        create_sqlite_db(
            &history1,
            "CREATE TABLE thread_items (
                 thread_id TEXT NOT NULL,
                 turn_id TEXT NOT NULL,
                 item_id TEXT NOT NULL,
                 rollout_ordinal INTEGER NOT NULL,
                 created_at_ms INTEGER NOT NULL,
                 item_type TEXT NOT NULL,
                 item_json TEXT NOT NULL
             );",
        );
        {
            let conn = Connection::open(&history1).unwrap();
            let items = [
                (
                    "thread-paginated",
                    1,
                    "userMessage",
                    json!({"type":"userMessage","id":"u1","content":[{"type":"text","text":"Audit crate"}]}),
                ),
                (
                    "thread-paginated",
                    2,
                    "reasoning",
                    json!({"type":"reasoning","id":"r1","summary":["Checking Cargo.toml"]}),
                ),
                (
                    "thread-paginated",
                    3,
                    "commandExecution",
                    json!({"type":"commandExecution","id":"c1","command":"cargo check","cwd":proj_alpha,"aggregatedOutput":"ok","exitCode":0,"status":"completed"}),
                ),
                (
                    "thread-paginated",
                    4,
                    "fileChange",
                    json!({"type":"fileChange","id":"f1","changes":[{"path":"src/lib.rs","diff":"+pub mod x;"}],"status":"completed"}),
                ),
                (
                    "thread-paginated",
                    5,
                    "mcpToolCall",
                    json!({"type":"mcpToolCall","id":"m1","server":"docs","tool":"search","arguments":{"q":"test"},"status":"completed","result":{"content":[{"type":"text","text":"found"}]}}),
                ),
                (
                    "thread-paginated",
                    6,
                    "webSearch",
                    json!({"type":"webSearch","id":"w1","query":"rust sqlite"}),
                ),
                (
                    "thread-paginated",
                    7,
                    "dynamicToolCall",
                    json!({"type":"dynamicToolCall","id":"d1","namespace":"browser","tool":"open","arguments":{"url":"https://example.com"},"status":"completed","contentItems":[{"type":"inputText","text":"opened"}],"success":true}),
                ),
                (
                    "thread-paginated",
                    8,
                    "agentMessage",
                    json!({"type":"agentMessage","id":"a1","text":"All checked."}),
                ),
                (
                    "thread-archived",
                    1,
                    "userMessage",
                    json!({"type":"userMessage","id":"u2","content":[{"type":"text","text":"Old question"}]}),
                ),
            ];
            for (tid, ord, kind, payload) in items {
                conn.execute(
                    "INSERT INTO thread_items (thread_id, turn_id, item_id, rollout_ordinal, created_at_ms, item_type, item_json)
                     VALUES (?1, 't1', ?2, ?3, 123456, ?4, ?5)",
                    rusqlite::params![tid, format!("item-{ord}"), ord, kind, payload.to_string()],
                )
                .unwrap();
            }
        }

        // .codex-global-state.json with an extra root
        fs::write(
            codex_home.join(".codex-global-state.json"),
            json!({
                "electron-saved-workspace-roots": [proj_extra.to_str().unwrap()]
            })
            .to_string(),
        )
        .unwrap();

        // Legacy rollout JSONL + session_index.jsonl not in SQLite
        let rollout_dir = codex_home.join("sessions/2026/12/05");
        fs::create_dir_all(&rollout_dir).unwrap();
        fs::write(
            codex_home.join("session_index.jsonl"),
            "{\"id\":\"thread-legacy\",\"thread_name\":\"Indexed Beta Task\"}\n",
        )
        .unwrap();
        fs::write(
            rollout_dir.join("rollout-legacy.jsonl"),
            [
                json!({"timestamp":"2026-12-05T01:00:00Z","type":"session_meta","payload":{"id":"thread-legacy","cwd":proj_beta,"source":"cli"}}).to_string(),
                json!({"timestamp":"2026-12-05T01:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Run beta"}]}}).to_string(),
                json!({"timestamp":"2026-12-05T01:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Beta done"}]}}).to_string(),
            ]
            .join("\n"),
        )
        .unwrap();

        let discovery = discover_codex_home(&codex_home).unwrap();
        assert_eq!(discovery.state_db_path.as_deref(), Some(state5.as_path()));
        assert_eq!(
            discovery.history_db_path.as_deref(),
            Some(history1.as_path())
        );
        assert_eq!(discovery.projects.len(), 4);

        let alpha = discovery
            .projects
            .iter()
            .find(|p| p.codex_project_id.as_deref() == Some("proj-alpha"))
            .unwrap();
        assert!(alpha.exists_on_disk);
        assert_eq!(alpha.active_session_count, 1);
        assert_eq!(alpha.archived_session_count, 1);

        let missing = discovery
            .projects
            .iter()
            .find(|p| p.codex_project_id.as_deref() == Some("proj-missing"))
            .unwrap();
        assert!(!missing.exists_on_disk);

        let beta = discovery
            .projects
            .iter()
            .find(|p| normalize_project_key(&p.root_path) == normalize_project_key(&proj_beta))
            .unwrap();
        assert_eq!(beta.active_session_count, 1);

        // Batch load excluding archived & subagents
        let selected: HashSet<PathBuf> = [proj_alpha.clone(), proj_beta.clone()]
            .into_iter()
            .collect();
        let batch = load_codex_batch(&discovery, &selected, &CodexImportOptions::default());
        assert_eq!(batch.sessions.len(), 2);

        let paginated = batch
            .sessions
            .iter()
            .find(|s| s.session.id == "thread-paginated")
            .unwrap();
        assert_eq!(paginated.session.title, "Paginated Task");
        assert_eq!(paginated.session.source, SessionSource::CodexDesktop);
        assert_eq!(paginated.session.engine, EngineKind::CodexCompatible);
        assert!(paginated.session.raw_events.is_empty());
        assert_eq!(paginated.session.messages[0].role, Role::User);
        assert_eq!(paginated.session.messages[0].content, "Audit crate");
        assert_eq!(
            paginated.session.messages[1].reasoning.as_deref(),
            Some("Checking Cargo.toml")
        );
        assert!(paginated.session.messages.iter().any(|m| m
            .tool_calls
            .as_ref()
            .is_some_and(|calls| calls[0].name == "bash")));
        assert!(paginated.session.messages.iter().any(|m| m
            .tool_calls
            .as_ref()
            .is_some_and(|calls| calls[0].name == "docs:search")));
        assert!(paginated.session.messages.iter().any(|m| m
            .tool_calls
            .as_ref()
            .is_some_and(|calls| calls[0].name == "browser:open")));
        assert_eq!(
            paginated.session.messages.last().unwrap().content,
            "All checked."
        );

        let legacy = batch
            .sessions
            .iter()
            .find(|s| s.session.id == "thread-legacy")
            .unwrap();
        assert_eq!(legacy.session.title, "Indexed Beta Task");
        assert_eq!(legacy.session.messages.len(), 2);

        // With include_archived = true and max_sessions_per_project = Some(1)
        let limited = load_codex_batch(
            &discovery,
            &[proj_alpha.clone()].into_iter().collect(),
            &CodexImportOptions {
                include_archived: true,
                include_subagents: false,
                max_sessions_per_project: Some(1),
                keep_raw_events: false,
            },
        );
        assert_eq!(limited.sessions.len(), 1);
        assert_eq!(limited.sessions[0].session.id, "thread-paginated");
    }
}
