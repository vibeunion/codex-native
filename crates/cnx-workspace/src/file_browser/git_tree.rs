use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use super::{run_command_bounded, sha256_hex};

/// 7-state semantic Git file status + collapsed ancestor `Descendant` dirty propagation,
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileGitStatus {
    #[default]
    None,
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Ignored,
    /// Propagated to ancestor directories containing one or more dirty descendants.
    Descendant,
}

impl FileGitStatus {
    pub fn short_badge(self) -> Option<&'static str> {
        match self {
            Self::Modified => Some("M"),
            Self::Added => Some("A"),
            Self::Deleted => Some("D"),
            Self::Renamed => Some("R"),
            Self::Untracked => Some("U"),
            Self::Ignored | Self::Descendant | Self::None => None,
        }
    }

    pub fn is_dirty_for_ancestor(self) -> bool {
        matches!(
            self,
            Self::Modified | Self::Added | Self::Deleted | Self::Renamed | Self::Untracked
        )
    }
}

fn priority(status: FileGitStatus) -> u8 {
    match status {
        FileGitStatus::None => 0,
        FileGitStatus::Ignored => 1,
        FileGitStatus::Descendant => 2,
        FileGitStatus::Untracked => 3,
        FileGitStatus::Added => 4,
        FileGitStatus::Renamed => 5,
        FileGitStatus::Deleted => 6,
        FileGitStatus::Modified => 7,
    }
}

fn classify_porcelain_xy(x: u8, y: u8) -> FileGitStatus {
    match (x, y) {
        (b'!', b'!') => FileGitStatus::Ignored,
        (b'?', b'?') => FileGitStatus::Untracked,
        (b'R', _) | (_, b'R') | (b'C', _) | (_, b'C') => FileGitStatus::Renamed,
        (b'D', _) | (_, b'D') => FileGitStatus::Deleted,
        (b'A', b' ') | (b'A', b'M') => FileGitStatus::Added,
        (b' ', b' ') => FileGitStatus::None,
        _ => FileGitStatus::Modified,
    }
}

fn normalize_git_rel_path(raw: &str) -> String {
    raw.trim_matches('/')
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

/// Parses `git status --porcelain=v1 --ignored=matching -z` output and propagates
/// `FileGitStatus::Descendant` up all ancestor directory paths.
pub fn parse_git_porcelain_z(raw: &[u8]) -> HashMap<String, FileGitStatus> {
    let mut map: HashMap<String, FileGitStatus> = HashMap::new();
    let mut parts = raw.split(|&b| b == 0).peekable();

    while let Some(record) = parts.next() {
        if record.len() < 4 {
            continue;
        }
        let x = record[0];
        let y = record[1];
        if record[2] != b' ' {
            continue;
        }
        let path_bytes = &record[3..];
        let rel = normalize_git_rel_path(&String::from_utf8_lossy(path_bytes));
        // In `-z` mode, rename/copy entries emit `<XY> <new_path>\0<orig_path>\0`.
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            let _ = parts.next();
        }
        if rel.is_empty() {
            continue;
        }
        let status = classify_porcelain_xy(x, y);
        if status == FileGitStatus::None {
            continue;
        }

        let slot = map.entry(rel.clone()).or_insert(FileGitStatus::None);
        if priority(status) > priority(*slot) {
            *slot = status;
        }

        if status.is_dirty_for_ancestor() {
            let mut cursor = rel.as_str();
            while let Some((parent, _)) = cursor.rsplit_once('/') {
                if parent.is_empty() {
                    break;
                }
                let parent_slot = map.entry(parent.to_string()).or_insert(FileGitStatus::None);
                if priority(FileGitStatus::Descendant) > priority(*parent_slot) {
                    *parent_slot = FileGitStatus::Descendant;
                }
                cursor = parent;
            }
        }
    }

    map
}

/// Resolves the effective Git status for `rel_path`, inheriting `Untracked` or `Ignored`
/// from an ancestor directory when Git reported the whole directory in porcelain output.
pub fn resolve_entry_git_status(
    status_map: &HashMap<String, FileGitStatus>,
    rel_path: &str,
    is_dir: bool,
) -> FileGitStatus {
    if status_map.is_empty() {
        return FileGitStatus::None;
    }
    if let Some(&direct) = status_map.get(rel_path) {
        if is_dir && direct.is_dirty_for_ancestor() {
            return FileGitStatus::Descendant;
        }
        return direct;
    }
    let mut cursor = rel_path;
    while let Some((parent, _)) = cursor.rsplit_once('/') {
        if let Some(&ancestor) = status_map.get(parent) {
            if matches!(ancestor, FileGitStatus::Untracked | FileGitStatus::Ignored) {
                return if is_dir && ancestor == FileGitStatus::Untracked {
                    FileGitStatus::Descendant
                } else {
                    ancestor
                };
            }
        }
        cursor = parent;
    }
    FileGitStatus::None
}

pub fn collect_workspace_git_status_map(workspace: &Path) -> HashMap<String, FileGitStatus> {
    let Ok(out) = run_command_bounded(
        "git",
        &["status", "--porcelain=v1", "--ignored=matching", "-z"],
        Some(workspace),
        Duration::from_millis(900),
        512 * 1024,
    ) else {
        return HashMap::new();
    };
    if !out.status.success() {
        return HashMap::new();
    }
    parse_git_porcelain_z(&out.stdout)
}

/// Secret-redacted summary of a workspace-local `.mcp.json` or `.codex/mcp.json` server entry
/// used by the Composer Admission Popover and `Settings -> MCP & Plugins` trust rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceMcpDeclaration {
    pub server_id: String,
    pub source_rel_path: String,
    pub transport_summary: String,
    pub env_keys: Vec<String>,
    pub sha256_digest: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceMcpScanReport {
    pub declarations: Vec<WorkspaceMcpDeclaration>,
    pub bundle_digest: String,
}

/// Scans `<workspace>/.mcp.json` and `<workspace>/.codex/mcp.json` without exposing secret
/// environment variable values. Environment values are hashed into `sha256_digest` so any
/// mutation invalidates prior trust immediately.
pub fn scan_workspace_mcp_declarations(workspace: &Path) -> WorkspaceMcpScanReport {
    let candidates = [".mcp.json", ".codex/mcp.json"];
    let mut declarations = Vec::new();

    for rel in candidates {
        let path = workspace.join(rel);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 512 * 1024 {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let servers_obj = json
            .get("mcpServers")
            .or_else(|| json.get("mcp_servers"))
            .and_then(serde_json::Value::as_object);
        let Some(servers) = servers_obj else {
            continue;
        };

        let mut sorted_ids: Vec<&String> = servers.keys().collect();
        sorted_ids.sort();

        for server_id in sorted_ids {
            let Some(cfg) = servers
                .get(server_id)
                .and_then(serde_json::Value::as_object)
            else {
                continue;
            };
            if cfg
                .get("disabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            {
                continue;
            }
            let command = cfg
                .get("command")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim();
            let url = cfg
                .get("url")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim();
            let args: Vec<String> = cfg
                .get("args")
                .and_then(serde_json::Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();

            let mut env_pairs: Vec<(String, String)> = cfg
                .get("env")
                .and_then(serde_json::Value::as_object)
                .map(|env_obj| {
                    env_obj
                        .iter()
                        .map(|(k, v)| {
                            let val_str = v
                                .as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| v.to_string());
                            (k.clone(), sha256_hex(val_str.as_bytes()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            env_pairs.sort_by(|a, b| a.0.cmp(&b.0));

            let transport_summary = if !command.is_empty() {
                if args.is_empty() {
                    command.to_string()
                } else {
                    format!("{command} {}", args.join(" "))
                }
            } else if !url.is_empty() {
                url.to_string()
            } else {
                "(unspecified transport)".to_string()
            };

            let mut canonical = format!("src={rel}\nid={server_id}\ncmd={command}\nurl={url}\n");
            for arg in &args {
                canonical.push_str("arg=");
                canonical.push_str(arg);
                canonical.push('\n');
            }
            for (k, v_hash) in &env_pairs {
                canonical.push_str("env=");
                canonical.push_str(k);
                canonical.push(':');
                canonical.push_str(v_hash);
                canonical.push('\n');
            }
            let sha256_digest = sha256_hex(canonical.as_bytes());
            let env_keys = env_pairs.into_iter().map(|(k, _)| k).collect();

            declarations.push(WorkspaceMcpDeclaration {
                server_id: server_id.clone(),
                source_rel_path: rel.to_string(),
                transport_summary,
                env_keys,
                sha256_digest,
            });
        }
    }

    let bundle_digest = if declarations.is_empty() {
        String::new()
    } else {
        let joined: String = declarations
            .iter()
            .map(|d| {
                format!(
                    "{}:{}:{}\n",
                    d.source_rel_path, d.server_id, d.sha256_digest
                )
            })
            .collect();
        sha256_hex(joined.as_bytes())
    };

    WorkspaceMcpScanReport {
        declarations,
        bundle_digest,
    }
}

pub(super) fn cmp_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        for (&ab, &bb) in a.as_bytes().iter().zip(b.as_bytes().iter()) {
            let ord = ab.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        return a.len().cmp(&b.len());
    }
    a.to_lowercase().cmp(&b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{
        parse_git_porcelain_z, resolve_entry_git_status, scan_workspace_mcp_declarations,
        FileGitStatus,
    };

    #[test]
    fn git_porcelain_z_parses_7_states_and_propagates_ancestor_descendant_dirty_state() {
        let sample = concat!(
            " M crates/cnx-desktop/src/settings.rs\0",
            "A  crates/cnx-desktop/src/toast_stack.rs\0",
            " D old/legacy.rs\0",
            "R  src/new_name.rs\0src/old_name.rs\0",
            "?? scratch/notes/\0",
            "!! target/\0",
        )
        .as_bytes();

        let map = parse_git_porcelain_z(sample);
        assert_eq!(
            resolve_entry_git_status(&map, "crates/cnx-desktop/src/settings.rs", false),
            FileGitStatus::Modified
        );
        assert_eq!(
            resolve_entry_git_status(&map, "crates/cnx-desktop/src/toast_stack.rs", false),
            FileGitStatus::Added
        );
        assert_eq!(
            resolve_entry_git_status(&map, "old/legacy.rs", false),
            FileGitStatus::Deleted
        );
        assert_eq!(
            resolve_entry_git_status(&map, "src/new_name.rs", false),
            FileGitStatus::Renamed
        );
        // Collapsed ancestor folders receive `Descendant` dirty dot!
        assert_eq!(
            resolve_entry_git_status(&map, "crates", true),
            FileGitStatus::Descendant
        );
        assert_eq!(
            resolve_entry_git_status(&map, "crates/cnx-desktop", true),
            FileGitStatus::Descendant
        );
        // Children inside untracked directory inherit `Untracked`; ignored folder does NOT dirty root!
        assert_eq!(
            resolve_entry_git_status(&map, "scratch/notes/todo.md", false),
            FileGitStatus::Untracked
        );
        assert_eq!(
            resolve_entry_git_status(&map, "target/debug/app", false),
            FileGitStatus::Ignored
        );
    }

    #[test]
    fn workspace_mcp_scanner_hashes_env_values_without_exposing_secrets() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".mcp.json"),
            r#"{
                "mcpServers": {
                    "pg-local": {
                        "command": "npx",
                        "args": ["-y", "@modelcontextprotocol/server-postgres"],
                        "env": {
                            "PGPASSWORD": "super-secret-db-password"
                        }
                    }
                }
            }"#,
        )
        .unwrap();

        let report1 = scan_workspace_mcp_declarations(dir.path());
        assert_eq!(report1.declarations.len(), 1);
        let decl = &report1.declarations[0];
        assert_eq!(decl.server_id, "pg-local");
        assert_eq!(decl.env_keys, vec!["PGPASSWORD".to_string()]);
        assert!(!format!("{decl:?}").contains("super-secret-db-password"));

        // Rotating secret value MUST rotate digest so untrusted mutations cannot slip past!
        std::fs::write(
            dir.path().join(".mcp.json"),
            r#"{
                "mcpServers": {
                    "pg-local": {
                        "command": "npx",
                        "args": ["-y", "@modelcontextprotocol/server-postgres"],
                        "env": {
                            "PGPASSWORD": "modified-secret-payload"
                        }
                    }
                }
            }"#,
        )
        .unwrap();
        let report2 = scan_workspace_mcp_declarations(dir.path());
        assert_ne!(report1.bundle_digest, report2.bundle_digest);
    }
}
