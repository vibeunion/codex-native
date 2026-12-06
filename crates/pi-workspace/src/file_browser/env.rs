use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvFileEntry {
    pub key: String,
    pub value: String,
    pub line_index: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvFileSnapshot {
    pub file_name: String,
    pub exists: bool,
    pub entries: Vec<EnvFileEntry>,
    pub missing_from_example: Vec<String>,
    pub gitignored: bool,
}

fn validate_allowlisted_env_file(file_name: &str) -> anyhow::Result<&'static str> {
    match file_name.trim() {
        ".env" => Ok(".env"),
        ".env.local" => Ok(".env.local"),
        ".env.development" => Ok(".env.development"),
        ".env.test" => Ok(".env.test"),
        ".env.example" => Ok(".env.example"),
        other => anyhow::bail!("Unsupported env file: {other}"),
    }
}

fn parse_env_assignment_line(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let body = trimmed
        .strip_prefix("export ")
        .map(|s| s.trim_start())
        .unwrap_or(trimmed);
    let (raw_k, raw_v) = body.split_once('=')?;
    let key = raw_k.trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return None;
    }
    let val = raw_v.trim().to_string();
    Some((key.to_string(), val))
}

pub fn parse_env_entries(raw: &str) -> Vec<EnvFileEntry> {
    let mut entries = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        if let Some((key, value)) = parse_env_assignment_line(line) {
            entries.push(EnvFileEntry {
                key,
                value,
                line_index: idx,
            });
        }
    }
    entries
}

fn format_env_value(value: &str) -> String {
    let cleaned = value.replace(['\r', '\n'], "");
    let needs_quotes =
        cleaned.contains(' ') && !(cleaned.starts_with('"') && cleaned.ends_with('"'));
    if needs_quotes {
        format!("\"{}\"", cleaned.replace('"', "\\\""))
    } else {
        cleaned
    }
}

pub fn upsert_env_key(raw: &str, key: &str, value: &str) -> anyhow::Result<String> {
    let clean_key = key.trim();
    anyhow::ensure!(
        !clean_key.is_empty()
            && clean_key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'),
        "Invalid env key name"
    );
    anyhow::ensure!(
        !value.contains('\n') && !value.contains('\r'),
        "Env value cannot contain newlines"
    );
    let formatted = format!("{clean_key}={}", format_env_value(value));
    let mut lines: Vec<String> = raw.lines().map(|l| l.to_string()).collect();
    let mut replaced = false;
    for line in &mut lines {
        if let Some((k, _)) = parse_env_assignment_line(line) {
            if k == clean_key {
                let prefix = if line.trim_start().starts_with("export ") {
                    "export "
                } else {
                    ""
                };
                *line = format!("{prefix}{formatted}");
                replaced = true;
                break;
            }
        }
    }
    if !replaced {
        lines.push(formatted);
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

pub fn delete_env_key(raw: &str, key: &str) -> String {
    let clean_key = key.trim();
    let lines: Vec<&str> = raw
        .lines()
        .filter(|line| {
            parse_env_assignment_line(line)
                .map(|(k, _)| k != clean_key)
                .unwrap_or(true)
        })
        .collect();
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

pub fn is_env_file_gitignored(workspace: &Path, file_name: &str) -> bool {
    let Ok(clean) = validate_allowlisted_env_file(file_name) else {
        return false;
    };
    if clean == ".env.example" {
        return true;
    }
    let gi_path = workspace.join(".gitignore");
    let Ok(raw) = std::fs::read_to_string(gi_path) else {
        return false;
    };
    for line in raw.lines() {
        let pat = line.trim();
        if pat.is_empty() || pat.starts_with('#') || pat.starts_with('!') {
            continue;
        }
        let pat_clean = pat.trim_start_matches("./").trim_start_matches('/');
        if pat_clean == clean
            || pat_clean == ".env*"
            || pat_clean == ".env.*" && clean.starts_with(".env.")
            || pat_clean == "*.env" && clean.ends_with(".env")
        {
            return true;
        }
    }
    false
}

pub fn load_workspace_env_snapshot(
    workspace: &Path,
    file_name: &str,
) -> anyhow::Result<EnvFileSnapshot> {
    let clean = validate_allowlisted_env_file(file_name)?;
    let root = std::fs::canonicalize(workspace)?;
    let target = workspace.join(clean);
    let (exists, entries) = if target.is_file() {
        let canon = std::fs::canonicalize(&target)?;
        anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
        let raw = std::fs::read_to_string(&canon)?;
        (true, parse_env_entries(&raw))
    } else {
        (false, Vec::new())
    };

    let existing_keys: HashSet<String> = entries.iter().map(|e| e.key.clone()).collect();
    let mut missing_from_example = Vec::new();
    if clean != ".env.example" {
        let example_path = workspace.join(".env.example");
        if example_path.is_file() {
            if let Ok(canon_ex) = std::fs::canonicalize(&example_path) {
                if canon_ex.starts_with(&root) {
                    if let Ok(ex_raw) = std::fs::read_to_string(&canon_ex) {
                        for ex_entry in parse_env_entries(&ex_raw) {
                            if !existing_keys.contains(&ex_entry.key)
                                && !missing_from_example.contains(&ex_entry.key)
                            {
                                missing_from_example.push(ex_entry.key);
                            }
                        }
                    }
                }
            }
        }
    }

    let gitignored = is_env_file_gitignored(workspace, clean);
    Ok(EnvFileSnapshot {
        file_name: clean.to_string(),
        exists,
        entries,
        missing_from_example,
        gitignored,
    })
}

fn resolve_safe_env_target(workspace: &Path, clean: &str) -> anyhow::Result<(PathBuf, bool)> {
    let root = std::fs::canonicalize(workspace)?;
    let target = root.join(clean);
    match std::fs::symlink_metadata(&target) {
        Ok(meta) => {
            anyhow::ensure!(
                !meta.file_type().is_symlink(),
                "Refusing to access symlinked env file: {clean}"
            );
            anyhow::ensure!(
                meta.file_type().is_file(),
                "Env target is not a regular file: {clean}"
            );
            let canon = std::fs::canonicalize(&target)?;
            anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
            Ok((canon, true))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok((target, false)),
        Err(err) => Err(err.into()),
    }
}

fn write_env_file_atomic_0600(root: &Path, target: &Path, content: &str) -> anyhow::Result<()> {
    use std::io::Write as _;
    let mut tmp = tempfile::NamedTempFile::new_in(root)?;
    tmp.write_all(content.as_bytes())?;
    tmp.flush()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let perms = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(tmp.path(), perms)?;
    }
    tmp.persist(target).map_err(|e| e.error)?;
    Ok(())
}

pub fn save_workspace_env_key(
    workspace: &Path,
    file_name: &str,
    key: &str,
    value: &str,
) -> anyhow::Result<EnvFileSnapshot> {
    let clean = validate_allowlisted_env_file(file_name)?;
    let root = std::fs::canonicalize(workspace)?;
    let (target, exists) = resolve_safe_env_target(workspace, clean)?;
    let raw = if exists {
        std::fs::read_to_string(&target)?
    } else {
        String::new()
    };
    let updated = upsert_env_key(&raw, key, value)?;
    write_env_file_atomic_0600(&root, &target, &updated)?;
    load_workspace_env_snapshot(workspace, clean)
}

pub fn delete_workspace_env_key(
    workspace: &Path,
    file_name: &str,
    key: &str,
) -> anyhow::Result<EnvFileSnapshot> {
    let clean = validate_allowlisted_env_file(file_name)?;
    let root = std::fs::canonicalize(workspace)?;
    let (target, exists) = resolve_safe_env_target(workspace, clean)?;
    if exists {
        let raw = std::fs::read_to_string(&target)?;
        let updated = delete_env_key(&raw, key);
        write_env_file_atomic_0600(&root, &target, &updated)?;
    }
    load_workspace_env_snapshot(workspace, clean)
}

pub fn sync_missing_env_keys_from_example(
    workspace: &Path,
    file_name: &str,
) -> anyhow::Result<(EnvFileSnapshot, usize)> {
    let clean = validate_allowlisted_env_file(file_name)?;
    let snap = load_workspace_env_snapshot(workspace, clean)?;
    if snap.missing_from_example.is_empty() {
        return Ok((snap, 0));
    }
    let root = std::fs::canonicalize(workspace)?;
    let (target, exists) = resolve_safe_env_target(workspace, clean)?;
    let mut raw = if exists {
        std::fs::read_to_string(&target)?
    } else {
        String::new()
    };
    let added = snap.missing_from_example.len();
    for key in &snap.missing_from_example {
        raw = upsert_env_key(&raw, key, "")?;
    }
    write_env_file_atomic_0600(&root, &target, &raw)?;
    let next = load_workspace_env_snapshot(workspace, clean)?;
    Ok((next, added))
}
