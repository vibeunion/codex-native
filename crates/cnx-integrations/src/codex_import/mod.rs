use std::path::PathBuf;

use cnx_protocol::session::Session;

mod discovery;
mod loader;
mod paths;

pub use discovery::{
    discover_codex_home, discover_for_workspace, discover_for_workspace_with_aliases,
    summarize_discovery_with_aliases,
};
pub use loader::{load_codex_batch, load_codex_session};
pub use paths::{
    codex_home_fingerprint, default_codex_home, discover_candidate_codex_homes,
    discover_candidate_codex_homes_from, find_moved_sibling_workspace, normalize_project_key,
};

#[derive(Debug, Clone, Default)]
pub struct CodexImportOptions {
    pub include_archived: bool,
    pub include_subagents: bool,
    pub include_exec: bool,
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
    pub is_exec: bool,
    pub source: String,
    pub history_mode: String,
    pub rollout_path: Option<PathBuf>,
    pub git_branch: Option<String>,
    pub model_provider: Option<String>,
    pub model: Option<String>,
    pub creator_account_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceCodexAutoSummary {
    pub codex_home: PathBuf,
    pub candidate_homes: Vec<PathBuf>,
    pub workspace_unimported_active: usize,
    pub workspace_total_active: usize,
    pub total_projects: usize,
    pub total_active_threads: usize,
    pub discovery: CodexDiscovery,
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

#[cfg(test)]
mod tests {
    use super::discovery::clean_title;
    use super::*;
    use cnx_protocol::types::{EngineKind, Role, SessionSource};
    use rusqlite::Connection;
    use serde_json::json;
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;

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
                include_exec: false,
                max_sessions_per_project: Some(1),
                keep_raw_events: false,
            },
        );
        assert_eq!(limited.sessions.len(), 1);
        assert_eq!(limited.sessions[0].session.id, "thread-paginated");
    }

    #[test]
    fn clean_title_strips_markdown_links_wrappers_and_files_preamble() {
        assert_eq!(
            clean_title("[核查李增330未清零](codex://threads/01a1a6c1-c71f-78)"),
            Some("核查李增330未清零".to_string())
        );
        assert_eq!(
            clean_title("###   Build Release Pipeline"),
            Some("Build Release Pipeline".to_string())
        );
        assert_eq!(
            clean_title(
                "# Files mentioned by the user:\n\n## crates/foo.rs\n\n整理量化策略与404选股"
            ),
            Some("整理量化策略与404选股".to_string())
        );
        assert_eq!(
            clean_title(
                "<environment_context>\n<cwd>/tmp/demo</cwd>\n</environment_context>\nFix bug in parser"
            ),
            Some("Fix bug in parser".to_string())
        );
        let long = "a".repeat(85);
        assert_eq!(clean_title(&long), Some(format!("{}…", "a".repeat(60))));
    }

    #[test]
    fn excludes_codex_exec_by_default_and_uses_session_index_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let codex_home = temp.path().join(".codex");
        fs::create_dir_all(&codex_home).unwrap();
        let proj = temp.path().join("workspace");
        let old_alias = temp.path().join("old-workspace");
        fs::create_dir_all(&proj).unwrap();

        let state5 = codex_home.join("state_5.sqlite");
        create_sqlite_db(
            &state5,
            "CREATE TABLE threads (
                 id TEXT PRIMARY KEY,
                 rollout_path TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 source TEXT NOT NULL,
                 originator TEXT,
                 cwd TEXT NOT NULL,
                 title TEXT NOT NULL,
                 name TEXT,
                 archived INTEGER NOT NULL DEFAULT 0,
                 project_id TEXT,
                 git_branch TEXT,
                 model_provider TEXT,
                 model TEXT
             );",
        );
        {
            let conn = Connection::open(&state5).unwrap();
            conn.execute(
                "INSERT INTO threads (id, created_at, updated_at, source, originator, cwd, title, name, archived, project_id, git_branch, model_provider, model)
                 VALUES ('t-idx', 100, 200, 'vscode', 'Codex Desktop', ?1, '# Files mentioned by the user:\n## a.rs\nraw body', NULL, 0, 'proj-alias', 'feat/nsh', 'openai', 'gpt-5.4')",
                [old_alias.to_str().unwrap()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO threads (id, created_at, updated_at, source, originator, cwd, title, name, archived)
                 VALUES ('t-exec', 110, 210, 'exec', 'codex_exec', ?1, 'Reply with ONLY: OK', NULL, 0)",
                [proj.to_str().unwrap()],
            )
            .unwrap();
        }
        fs::write(
            codex_home.join("session_index.jsonl"),
            "{\"id\":\"t-idx\",\"thread_name\":\"Indexed SQLite Title\"}\n",
        )
        .unwrap();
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
            for (tid, text) in [
                ("t-idx", "user question"),
                ("t-exec", "Reply with ONLY: OK"),
            ] {
                conn.execute(
                    "INSERT INTO thread_items (thread_id, turn_id, item_id, rollout_ordinal, created_at_ms, item_type, item_json)
                     VALUES (?1, 'turn-1', 'item-1', 1, 1000, 'userMessage', ?2)",
                    rusqlite::params![tid, json!({"type":"userMessage","id":"u1","content":[{"type":"text","text":text}]}).to_string()],
                )
                .unwrap();
            }
        }

        let fp1 = codex_home_fingerprint(&codex_home);
        let discovery = discover_codex_home(&codex_home).unwrap();
        let idx_thread = discovery.threads.iter().find(|t| t.id == "t-idx").unwrap();
        assert_eq!(idx_thread.title, "Indexed SQLite Title");
        assert!(!idx_thread.is_exec);
        let exec_thread = discovery.threads.iter().find(|t| t.id == "t-exec").unwrap();
        assert!(exec_thread.is_exec);

        let selected: HashSet<PathBuf> = [proj.clone(), old_alias.clone()].into_iter().collect();
        let default_batch = load_codex_batch(&discovery, &selected, &CodexImportOptions::default());
        assert_eq!(default_batch.sessions.len(), 1);
        let imported = &default_batch.sessions[0].session;
        assert_eq!(imported.id, "t-idx");
        assert_eq!(imported.cwd.as_deref(), Some(old_alias.to_str().unwrap()));
        assert_eq!(imported.git_branch.as_deref(), Some("feat/nsh"));
        assert_eq!(imported.model_provider.as_deref(), Some("openai"));
        assert_eq!(imported.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(imported.codex_project_id.as_deref(), Some("proj-alias"));

        let moved_parent = temp.path().join("moved-parent");
        let moved_target = moved_parent.join("old-workspace");
        fs::create_dir_all(&moved_target).unwrap();
        assert_eq!(
            find_moved_sibling_workspace(&old_alias, &moved_parent),
            Some(moved_target)
        );
        assert_eq!(find_moved_sibling_workspace(&proj, &moved_parent), None);

        let with_exec = load_codex_batch(
            &discovery,
            &selected,
            &CodexImportOptions {
                include_exec: true,
                ..Default::default()
            },
        );
        assert_eq!(with_exec.sessions.len(), 2);

        let summary = summarize_discovery_with_aliases(
            discovery,
            vec![codex_home.clone()],
            &proj,
            &[old_alias],
            &HashSet::new(),
        );
        assert_eq!(summary.workspace_total_active, 1);
        assert_eq!(summary.workspace_unimported_active, 1);

        fs::write(codex_home.join("state_5.sqlite-wal"), "wal-update").unwrap();
        let fp2 = codex_home_fingerprint(&codex_home);
        assert_ne!(fp1, fp2);
    }

    #[test]
    fn discovers_candidate_codex_homes_and_workspace_unimported_counts() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let default_codex = home.join(".codex");
        let profile_codex = default_codex.join("profiles/work");
        let deleted_dir = home.join(".codex-session-delete");
        let extra_codex = home.join(".codex-extra");
        fs::create_dir_all(&default_codex).unwrap();
        fs::create_dir_all(&profile_codex).unwrap();
        fs::create_dir_all(&deleted_dir).unwrap();
        fs::create_dir_all(&extra_codex).unwrap();

        fs::write(default_codex.join("config.toml"), "model = \"gpt-5.4\"\n").unwrap();
        fs::write(profile_codex.join("auth.json"), "{}").unwrap();
        fs::write(deleted_dir.join("auth.json"), "{}").unwrap();
        fs::write(extra_codex.join("sessions.txt"), "not a codex home").unwrap();

        let candidates = discover_candidate_codex_homes_from(None, Some(home), &[]);
        assert_eq!(candidates.len(), 2);
        assert!(candidates.contains(&default_codex));
        assert!(candidates.contains(&profile_codex));
    }

    #[test]
    fn rollout_discovery_handles_hash_suffixes_and_skips_cyclic_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let codex_home = temp.path().join("codex");
        let sessions_dir = codex_home.join("sessions/2026/12");
        fs::create_dir_all(&sessions_dir).unwrap();
        fs::write(
            sessions_dir.join("rollout-2026-12-06-thread-abc-123.jsonl"),
            "{\"type\":\"session_meta\",\"timestamp\":\"2026-12-06T00:00:00Z\",\"payload\":{\"id\":\"thread-abc-123\",\"cwd\":\"/tmp/demo\"}}\n",
        )
        .unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(codex_home.join("sessions"), sessions_dir.join("loop-link"))
                .unwrap();
        }

        let discovery = discover_codex_home(&codex_home).expect("discover without symlink loop");
        assert_eq!(discovery.threads.len(), 1);
        assert_eq!(discovery.threads[0].id, "thread-abc-123");

        let mut map = std::collections::HashMap::new();
        map.insert("thread-abc-123".to_string(), discovery.threads[0].clone());
        assert_eq!(
            discovery::find_matching_thread_id("rollout-2026-12-06-thread-abc-123", &map)
                .as_deref(),
            Some("thread-abc-123")
        );
        assert_eq!(
            discovery::find_matching_thread_id("thread-abc-123", &map).as_deref(),
            Some("thread-abc-123")
        );
    }
}
