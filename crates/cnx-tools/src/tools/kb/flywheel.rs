//! Domain-agnostic Human-in-the-Loop Structured Document Extraction Flywheel,
//! Remote-to-Local Read-Only Mount Path Mapper, and Workspace Memory Sync.
//!
//! Layout under `<workspace>/.codex/kb/`:
//! - `schemas/<schema_slug>.json` — Reusable table/document Extraction Schemas (`COL01..COLnn` column semantics & key syntax)
//! - `cases/<case_slug>.json` — Extracted / human-reviewed ground-truth records (`review_status = pending | verified | rejected`)
//! - `mounts.json` — Remote index path prefix (`/share/...`, `/volume1/...`, `smb://...`) -> local mounted path

use crate::skill_recorder::redact_sensitive_text;
use crate::tools::Tool;
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    #[default]
    Pending,
    Verified,
    Rejected,
}

impl ReviewStatus {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "verified" | "approved" | "confirmed" => Self::Verified,
            "rejected" | "invalid" => Self::Rejected,
            _ => Self::Pending,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Verified => "verified",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaColumnSpec {
    pub col_id: String,
    pub field_key: String,
    pub header_label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub extraction_hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractionSchema {
    pub schema_id: String,
    pub issuer: String,
    pub doc_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key_prefix: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key_syntax: String,
    #[serde(default)]
    pub columns: Vec<SchemaColumnSpec>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_context: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_doc: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlignedField {
    pub col_id: String,
    pub semantic_name: String,
    pub raw_value: String,
    pub clean_value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub anomaly_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedCaseRecord {
    pub case_id: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub issuer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub doc_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub schema_id: String,
    #[serde(default)]
    pub review_status: ReviewStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_page: Option<usize>,
    #[serde(default)]
    pub raw_cells: BTreeMap<String, String>,
    #[serde(default)]
    pub aligned_fields: Vec<AlignedField>,
    #[serde(default)]
    pub anomalies: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMountEntry {
    pub remote_prefix: String,
    pub local_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMountConfig {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub remote_host: String,
    #[serde(default)]
    pub mounts: Vec<RemoteMountEntry>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn sanitize_kb_id(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || (!ch.is_ascii() && ch.is_alphanumeric()) {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "item".to_string()
    } else {
        out.chars().take(80).collect()
    }
}

fn kb_root(workspace_dir: &Path) -> PathBuf {
    workspace_dir.join(".codex").join("kb")
}

fn schemas_dir(workspace_dir: &Path) -> PathBuf {
    kb_root(workspace_dir).join("schemas")
}

fn cases_dir(workspace_dir: &Path) -> PathBuf {
    kb_root(workspace_dir).join("cases")
}

fn mounts_file(workspace_dir: &Path) -> PathBuf {
    kb_root(workspace_dir).join("mounts.json")
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            bail!("Refusing to overwrite symlink {}", path.display());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed creating KB directory {}", parent.display()))?;
    }
    let body = serde_json::to_vec_pretty(value)?;
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    std::fs::write(&tmp, &body)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn read_json_dir<T: for<'de> Deserialize<'de>>(dir: &Path) -> Vec<T> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|p| {
            let meta = std::fs::symlink_metadata(&p).ok()?;
            if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
                return None;
            }
            let raw = std::fs::read_to_string(&p).ok()?;
            serde_json::from_str::<T>(&raw).ok()
        })
        .collect()
}

pub fn load_all_schemas(workspace_dir: &Path) -> Vec<ExtractionSchema> {
    read_json_dir(&schemas_dir(workspace_dir))
}

pub fn load_all_cases(workspace_dir: &Path) -> Vec<VerifiedCaseRecord> {
    read_json_dir(&cases_dir(workspace_dir))
}

pub fn load_mount_config(workspace_dir: &Path) -> RemoteMountConfig {
    let path = mounts_file(workspace_dir);
    let mut cfg: RemoteMountConfig = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    if let Ok(env_map) = std::env::var("CNX_MOUNT_PATH_MAP") {
        for pair in env_map.split(';') {
            let Some((rem_p, loc_p)) = pair.split_once('=') else {
                continue;
            };
            let rem_clean = rem_p.trim();
            let loc_clean = loc_p.trim();
            if !rem_clean.is_empty()
                && !loc_clean.is_empty()
                && !cfg.mounts.iter().any(|m| m.remote_prefix == rem_clean)
            {
                cfg.mounts.push(RemoteMountEntry {
                    remote_prefix: rem_clean.to_string(),
                    local_path: loc_clean.to_string(),
                    label: String::new(),
                });
            }
        }
    }
    cfg
}

/// Resolves a local path, SMB/NFS/UNC path, or remote search engine path
/// (e.g. `/volume1/<Share>/...`, `/share/<Volume>/<Share>/...`, `smb://<host>/<Share>/...`)
/// to an accessible local or OS-mounted file path.
pub fn resolve_document_path(workspace_dir: &Path, raw_path: &str) -> Result<PathBuf> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        bail!("Document path cannot be empty");
    }

    // 1. Direct workspace-relative or absolute host path if it already exists on disk.
    let direct = PathBuf::from(trimmed);
    if direct.is_absolute() && direct.is_file() {
        return Ok(direct);
    }
    let ws_joined = workspace_dir.join(trimmed);
    if ws_joined.is_file() {
        return Ok(ws_joined);
    }

    let normalized_slashes = trimmed.replace('\\', "/");
    let cfg = load_mount_config(workspace_dir);

    // 2. Explicit remote prefix mappings from `.codex/kb/mounts.json` or `CNX_MOUNT_PATH_MAP`.
    let mut sorted_mounts = cfg.mounts.clone();
    sorted_mounts.sort_by_key(|b| std::cmp::Reverse(b.remote_prefix.len()));
    for m in &sorted_mounts {
        let prefix = m
            .remote_prefix
            .trim()
            .trim_end_matches('/')
            .replace('\\', "/");
        if prefix.is_empty() {
            continue;
        }
        if let Some(rel) = normalized_slashes.strip_prefix(&prefix) {
            let rel_clean = rel.trim_start_matches('/');
            let mut candidate = PathBuf::from(&m.local_path);
            for seg in rel_clean.split('/').filter(|s| !s.is_empty() && *s != "..") {
                candidate.push(seg);
            }
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    // 3. Universal network share URI / POSIX NAS volume normalization:
    //    - `smb://<host>/<Share>/<Rest>` or `file://<host>/<Share>/<Rest>`
    //    - `/volume1/<Share>/<Rest>`..`/volume9/<Share>/<Rest>`
    //    - `/share/<Vol>_DATA/<Share>/<Rest>` or `/share/<Share>/<Rest>`
    let share_and_rel: Option<(Option<String>, String, String)> = if let Some(after_uri) =
        normalized_slashes
            .strip_prefix("smb://")
            .or_else(|| normalized_slashes.strip_prefix("file://"))
    {
        let mut parts = after_uri.splitn(3, '/');
        let host = parts.next().map(str::to_string).filter(|s| !s.is_empty());
        let share = parts.next().unwrap_or("").to_string();
        let rest = parts.next().unwrap_or("").to_string();
        (!share.is_empty()).then_some((host, share, rest))
    } else if normalized_slashes.starts_with("/volume")
        && normalized_slashes
            .as_bytes()
            .get(7)
            .is_some_and(u8::is_ascii_digit)
    {
        let parts: Vec<&str> = normalized_slashes
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() >= 3 {
            let share = parts[1].to_string();
            let rest = parts[2..].join("/");
            let host =
                (!cfg.remote_host.trim().is_empty()).then(|| cfg.remote_host.trim().to_string());
            Some((host, share, rest))
        } else {
            None
        }
    } else if let Some(after_share) = normalized_slashes.strip_prefix("/share/") {
        let mut parts: Vec<&str> = after_share.split('/').filter(|s| !s.is_empty()).collect();
        if !parts.is_empty()
            && (parts[0].ends_with("_DATA")
                || parts[0].starts_with("CACHEDEV")
                || parts[0].starts_with("ZFS")
                || parts[0].starts_with("HDA")
                || parts[0].starts_with("MD"))
        {
            parts.remove(0);
        }
        if parts.len() >= 2 {
            let share = parts.remove(0).to_string();
            let rest = parts.join("/");
            let host =
                (!cfg.remote_host.trim().is_empty()).then(|| cfg.remote_host.trim().to_string());
            Some((host, share, rest))
        } else {
            None
        }
    } else {
        None
    };

    if let Some((host_opt, share, rest)) = share_and_rel {
        let mut roots: Vec<PathBuf> = vec![
            PathBuf::from("/Volumes").join(&share),
            PathBuf::from("/mnt").join(&share),
            PathBuf::from("/media").join(&share),
        ];
        if let Some(host) = host_opt.or_else(|| std::env::var("CNX_REMOTE_HOST").ok()) {
            let h = host.trim();
            if !h.is_empty() {
                roots.push(PathBuf::from(format!(r"\\{h}\{share}")));
            }
        }
        for root in roots {
            let mut candidate = root;
            for seg in rest.split('/').filter(|s| !s.is_empty() && *s != "..") {
                candidate.push(seg);
            }
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    bail!(
        "Document '{}' not found locally or via mounted network shares. Mount the read-only share locally and register the path prefix via `kb_flywheel` (`action: \"configure_mount\"`) or `CNX_MOUNT_PATH_MAP`.",
        raw_path
    )
}

/// Detects universal PDF/table extraction defects such as glued adjacent numeric columns
/// (e.g. `30001.2` from `3000` + `1.2`, or `125000.35`), multi-decimal tokens (`0.051.20`),
/// and unmapped bare column placeholders (`COL01..COLnn`).
pub fn detect_table_anomalies(text: &str, raw_cells: &BTreeMap<String, String>) -> Vec<String> {
    let mut warnings = Vec::new();

    if !raw_cells.is_empty()
        && raw_cells
            .keys()
            .all(|k| k.to_ascii_uppercase().starts_with("COL"))
    {
        warnings.push(
            "Raw cells use unmapped bare column IDs (COL01..COLnn); verify physical page table headers before formal use.".to_string(),
        );
    }

    let mut check_token = |label: &str, token: &str| {
        let cleaned = token
            .trim_matches(|c: char| matches!(c, '|' | ',' | ';' | '(' | ')' | '[' | ']'))
            .trim();
        if cleaned.len() < 5 {
            return;
        }
        let dot_count = cleaned.chars().filter(|c| *c == '.').count();
        let all_num_punct = cleaned
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | '±' | '%'));
        if all_num_punct && dot_count >= 2 {
            let msg = format!(
                "Suspected glued multi-decimal numeric cell in {label}: '{cleaned}' (multiple decimal values concatenated without delimiter)"
            );
            if !warnings.contains(&msg) {
                warnings.push(msg);
            }
            return;
        }
        if let Some((int_part, frac_part)) = cleaned.split_once('.') {
            if int_part.len() >= 5
                && int_part.chars().all(|c| c.is_ascii_digit())
                && !frac_part.is_empty()
                && frac_part.len() <= 3
                && frac_part.chars().all(|c| c.is_ascii_digit())
            {
                let prefix = &int_part[..int_part.len() - 1];
                let glued_lead = &int_part[int_part.len() - 1..];
                if prefix.ends_with("00") {
                    let msg = format!(
                        "Suspected glued adjacent columns in {label}: '{cleaned}' (likely '{prefix}' glued with '{glued_lead}.{frac_part}'; inspect rendered PDF page image to confirm)"
                    );
                    if !warnings.contains(&msg) {
                        warnings.push(msg);
                    }
                }
            }
        }
    };

    for (col, val) in raw_cells {
        for tok in val.split_whitespace() {
            check_token(col, tok);
        }
    }
    for tok in text.split_whitespace().take(1200) {
        check_token("page_text", tok);
    }
    warnings
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MemoryMirrorRecord {
    id: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    workspace_key: Option<String>,
    title: String,
    content: String,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    updated_at: u64,
}

fn default_memory_json_path() -> PathBuf {
    let slug = cnx_protocol::AppIdentity::compiled_slug();
    let dot_dir = format!(".{slug}");
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .map(|d| d.join(dot_dir).join("memories.json"))
        .unwrap_or_else(|| std::env::temp_dir().join(format!("{slug}-memories.json")))
}

/// Syncs a compact pointer note into Codex Native's durable Workspace Memory store
/// (`~/.<slug>/memories.json`) so future sessions immediately recall active Extraction Schemas & Mounts.
pub fn sync_workspace_memory_pointer(
    workspace_dir: &Path,
    memory_path_override: Option<&Path>,
    id_suffix: &str,
    title: &str,
    content: &str,
) {
    let store_path = memory_path_override
        .map(Path::to_path_buf)
        .unwrap_or_else(default_memory_json_path);
    let mut records: Vec<MemoryMirrorRecord> = std::fs::read_to_string(&store_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    let ws_key = std::fs::canonicalize(workspace_dir)
        .unwrap_or_else(|_| workspace_dir.to_path_buf())
        .to_string_lossy()
        .to_string();
    let mem_id = format!("kb-{}", sanitize_kb_id(id_suffix));
    let safe_title = redact_sensitive_text(title);
    let safe_content = redact_sensitive_text(content);
    let ts = now_secs();

    if let Some(existing) = records
        .iter_mut()
        .find(|r| r.id == mem_id && r.workspace_key.as_deref() == Some(ws_key.as_str()))
    {
        existing.title = safe_title;
        existing.content = safe_content;
        existing.updated_at = ts;
    } else {
        records.push(MemoryMirrorRecord {
            id: mem_id,
            scope: "workspace".to_string(),
            workspace_key: Some(ws_key),
            title: safe_title,
            content: safe_content,
            pinned: true,
            updated_at: ts,
        });
    }
    let _ = write_json_atomic(&store_path, &records);
}

pub fn match_schemas_for_hint(workspace_dir: &Path, hint: &str) -> Vec<ExtractionSchema> {
    let lower = hint.to_lowercase();
    load_all_schemas(workspace_dir)
        .into_iter()
        .filter(|rb| {
            (!rb.issuer.is_empty() && lower.contains(&rb.issuer.to_lowercase()))
                || (!rb.doc_type.is_empty() && lower.contains(&rb.doc_type.to_lowercase()))
                || (!rb.key_prefix.is_empty() && lower.contains(&rb.key_prefix.to_lowercase()))
                || lower.contains(&rb.schema_id.to_lowercase())
        })
        .collect()
}

/// Deterministic lookup used automatically by `kb_search` before falling back to fuzzy chunks.
pub fn format_flywheel_priority_matches(workspace_dir: &Path, query: &str) -> Option<String> {
    let q_lower = query.trim().to_lowercase();
    if q_lower.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = q_lower
        .split_whitespace()
        .filter(|t| !t.is_empty())
        .collect();

    let mut sections = Vec::new();
    for case in load_all_cases(workspace_dir) {
        let hay = format!(
            "{} {} {} {} {}",
            case.key, case.case_id, case.issuer, case.doc_type, case.notes
        )
        .to_lowercase();
        let matched = hay.contains(&q_lower)
            || q_lower.contains(&case.key.to_lowercase())
            || (!tokens.is_empty() && tokens.iter().all(|t| hay.contains(t)));
        if !matched || case.review_status == ReviewStatus::Rejected {
            continue;
        }
        let badge = match case.review_status {
            ReviewStatus::Verified => "VERIFIED RECORD — Deterministic Ground Truth",
            ReviewStatus::Pending => {
                "PENDING RECORD — review_status=pending (Confirm against physical page before formal use)"
            }
            ReviewStatus::Rejected => "REJECTED",
        };
        let fields_str = case
            .aligned_fields
            .iter()
            .map(|f| {
                if f.anomaly_note.is_empty() {
                    format!("  - {} ({}): {}", f.semantic_name, f.col_id, f.clean_value)
                } else {
                    format!(
                        "  - {} ({}): {} [raw='{}', note: {}]",
                        f.semantic_name, f.col_id, f.clean_value, f.raw_value, f.anomaly_note
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let page_str = case
            .physical_page
            .map(|p| format!(" p{p}"))
            .unwrap_or_default();
        sections.push(format!(
            "[{badge}] key=\"{}\" | issuer=\"{}\" | doc_type=\"{}\" | source=\"{}{}\"\n{}",
            case.key, case.issuer, case.doc_type, case.source_path, page_str, fields_str
        ));
    }

    for rb in load_all_schemas(workspace_dir) {
        let hay = format!(
            "{} {} {} {}",
            rb.schema_id, rb.issuer, rb.doc_type, rb.key_prefix
        )
        .to_lowercase();
        let matched = hay.contains(&q_lower)
            || (!rb.key_prefix.is_empty() && q_lower.contains(&rb.key_prefix.to_lowercase()))
            || (!tokens.is_empty() && tokens.iter().any(|t| t.len() >= 2 && hay.contains(t)));
        if !matched {
            continue;
        }
        let cols = rb
            .columns
            .iter()
            .map(|c| {
                if c.unit.is_empty() {
                    format!("{}={}", c.col_id, c.header_label)
                } else {
                    format!("{}={} ({})", c.col_id, c.header_label, c.unit)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        sections.push(format!(
            "[EXTRACTION SCHEMA] schema_id=\"{}\" | {} × {} (prefix: {})\n  Columns: {}\n  Key Syntax: {}\n  Defaults: {}",
            rb.schema_id,
            rb.issuer,
            rb.doc_type,
            if rb.key_prefix.is_empty() { "*" } else { &rb.key_prefix },
            cols,
            rb.key_syntax,
            rb.default_context
        ));
    }

    (!sections.is_empty()).then(|| sections.join("\n\n"))
}

fn required_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing required non-empty parameter '{key}'"))
}

fn optional_str<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub struct KbFlywheelTool {
    workspace_dir: PathBuf,
    memory_store_override: Option<PathBuf>,
}

impl KbFlywheelTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            memory_store_override: None,
        }
    }

    pub fn with_memory_store(mut self, memory_path: impl Into<PathBuf>) -> Self {
        self.memory_store_override = Some(memory_path.into());
        self
    }
}

#[async_trait]
impl Tool for KbFlywheelTool {
    fn name(&self) -> &str {
        "kb_flywheel"
    }

    fn description(&self) -> &str {
        "Manage human-verified structured document records (`.codex/kb/cases/*.json` with `review_status = pending | verified | rejected`), reusable table/document Extraction Schemas (`.codex/kb/schemas/*.json` column & key definitions), and remote-to-local read-only share path mappings (`.codex/kb/mounts.json`). Automatically syncs durable pointers into workspace memory."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["lookup", "list", "upsert_case", "verify_case", "upsert_schema", "configure_mount"],
                    "description": "Flywheel operation to run"
                },
                "query": {
                    "type": "string",
                    "description": "For `lookup`: record key, identifier, issuer, or document type query"
                },
                "key": {
                    "type": "string",
                    "description": "For `upsert_case` / `verify_case`: primary record identifier (e.g. clause ID, account code, SKU, approval number, or item key)"
                },
                "issuer": {
                    "type": "string",
                    "description": "Organization, publisher, template owner, or counterparty namespace"
                },
                "doc_type": {
                    "type": "string",
                    "description": "Document or table category (e.g. 'contract-schedule', 'audit-workpaper', 'specification', 'policy-table')"
                },
                "schema_id": {
                    "type": "string",
                    "description": "Extraction schema slug/ID (auto-derived from `issuer` + `doc_type` if omitted)"
                },
                "key_prefix": {
                    "type": "string",
                    "description": "For `upsert_schema`: optional record key prefix or family code"
                },
                "key_syntax": {
                    "type": "string",
                    "description": "For `upsert_schema`: identifier encoding or naming rule breakdown"
                },
                "default_context": {
                    "type": "string",
                    "description": "For `upsert_schema`: document-wide baseline conditions, scope, or assumptions"
                },
                "columns": {
                    "type": "array",
                    "description": "For `upsert_schema`: ordered table column semantic definitions",
                    "items": {
                        "type": "object",
                        "properties": {
                            "col_id": { "type": "string" },
                            "field_key": { "type": "string" },
                            "header_label": { "type": "string" },
                            "unit": { "type": "string" },
                            "extraction_hint": { "type": "string" }
                        },
                        "required": ["col_id", "header_label"]
                    }
                },
                "source_path": { "type": "string", "description": "Source PDF/DOCX path on local disk or mounted network share" },
                "physical_page": { "type": "integer", "minimum": 1, "description": "1-indexed physical page verified in source document" },
                "raw_cells": {
                    "type": "object",
                    "description": "Raw unaligned cells keyed by column ID (e.g. {\"COL01\": \"...\", \"COL04\": \"...\"})"
                },
                "aligned_fields": {
                    "type": "array",
                    "description": "Header-aligned semantic fields",
                    "items": {
                        "type": "object",
                        "properties": {
                            "col_id": { "type": "string" },
                            "semantic_name": { "type": "string" },
                            "raw_value": { "type": "string" },
                            "clean_value": { "type": "string" },
                            "anomaly_note": { "type": "string" }
                        },
                        "required": ["semantic_name", "clean_value"]
                    }
                },
                "review_status": {
                    "type": "string",
                    "enum": ["pending", "verified", "rejected"],
                    "description": "Defaults to 'pending'. Promoting to 'verified' requires `user_confirmed: true`."
                },
                "user_confirmed": {
                    "type": "boolean",
                    "description": "Must be true when promoting a record to `review_status: 'verified'` after user confirmation"
                },
                "notes": { "type": "string" },
                "remote_host": { "type": "string", "description": "For `configure_mount`: file server or NAS IP/hostname" },
                "remote_prefix": { "type": "string", "description": "For `configure_mount`: remote index path prefix (e.g. '/volume1/Docs', '/share/Docs', or 'smb://server/Docs')" },
                "local_path": { "type": "string", "description": "For `configure_mount`: local read-only mounted directory (e.g. '/Volumes/Docs', '/mnt/docs', or 'Z:\\\\Docs')" },
                "label": { "type": "string", "description": "Optional storage/source label" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let action = required_str(&arguments, "action")?;

        match action {
            "lookup" => {
                let q = optional_str(&arguments, "query")
                    .or_else(|| optional_str(&arguments, "key"))
                    .ok_or_else(|| anyhow!("kb_flywheel `lookup` requires 'query' or 'key'"))?;
                Ok(
                    format_flywheel_priority_matches(&self.workspace_dir, q).unwrap_or_else(|| {
                        format!("No verified/pending Records or Extraction Schemas matched '{q}'.")
                    }),
                )
            }
            "list" => {
                let cases = load_all_cases(&self.workspace_dir);
                let schemas = load_all_schemas(&self.workspace_dir);
                let mounts = load_mount_config(&self.workspace_dir);
                let verified = cases
                    .iter()
                    .filter(|c| c.review_status == ReviewStatus::Verified)
                    .count();
                let pending = cases
                    .iter()
                    .filter(|c| c.review_status == ReviewStatus::Pending)
                    .count();
                let mut lines = vec![format!(
                    "KB Flywheel Summary: {} record(s) ({} verified, {} pending), {} schema(s), {} mount mapping(s).",
                    cases.len(),
                    verified,
                    pending,
                    schemas.len(),
                    mounts.mounts.len()
                )];
                for rb in &schemas {
                    lines.push(format!(
                        "- [Schema] `{}`: {} × {} ({} columns)",
                        rb.schema_id,
                        rb.issuer,
                        rb.doc_type,
                        rb.columns.len()
                    ));
                }
                for c in &cases {
                    lines.push(format!(
                        "- [Record:{}] `{}` ({} {}) — {}",
                        c.review_status.as_str(),
                        c.key,
                        c.issuer,
                        c.doc_type,
                        c.source_path
                    ));
                }
                for m in &mounts.mounts {
                    lines.push(format!(
                        "- [Mount] `{}` -> `{}` {}",
                        m.remote_prefix,
                        m.local_path,
                        if m.label.is_empty() {
                            String::new()
                        } else {
                            format!("({})", m.label)
                        }
                    ));
                }
                Ok(lines.join("\n"))
            }
            "upsert_schema" => {
                let issuer = required_str(&arguments, "issuer")?.to_string();
                let doc_type = required_str(&arguments, "doc_type")?.to_string();
                let schema_id = optional_str(&arguments, "schema_id")
                    .map(sanitize_kb_id)
                    .unwrap_or_else(|| sanitize_kb_id(&format!("{issuer}-{doc_type}")));
                let key_prefix = optional_str(&arguments, "key_prefix")
                    .unwrap_or("")
                    .to_string();
                let key_syntax = optional_str(&arguments, "key_syntax")
                    .unwrap_or("")
                    .to_string();
                let default_context = optional_str(&arguments, "default_context")
                    .unwrap_or("")
                    .to_string();
                let source_doc = optional_str(&arguments, "source_path")
                    .unwrap_or("")
                    .to_string();

                let columns: Vec<SchemaColumnSpec> = arguments
                    .get("columns")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .enumerate()
                            .filter_map(|(idx, item)| {
                                let header_label = item
                                    .get("header_label")
                                    .and_then(Value::as_str)?
                                    .trim()
                                    .to_string();
                                let col_id = item
                                    .get("col_id")
                                    .and_then(Value::as_str)
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| format!("COL{:02}", idx + 1));
                                let field_key = item
                                    .get("field_key")
                                    .and_then(Value::as_str)
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| sanitize_kb_id(&header_label));
                                Some(SchemaColumnSpec {
                                    col_id,
                                    field_key,
                                    header_label,
                                    unit: item
                                        .get("unit")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .trim()
                                        .to_string(),
                                    extraction_hint: item
                                        .get("extraction_hint")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .trim()
                                        .to_string(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let schema = ExtractionSchema {
                    schema_id: schema_id.clone(),
                    issuer: issuer.clone(),
                    doc_type: doc_type.clone(),
                    key_prefix: key_prefix.clone(),
                    key_syntax,
                    columns,
                    default_context,
                    source_doc,
                    updated_at: now_secs(),
                };
                let target = schemas_dir(&self.workspace_dir).join(format!("{schema_id}.json"));
                write_json_atomic(&target, &schema)?;

                let col_summary = schema
                    .columns
                    .iter()
                    .map(|c| format!("{}={}", c.col_id, c.header_label))
                    .collect::<Vec<_>>()
                    .join(", ");
                sync_workspace_memory_pointer(
                    &self.workspace_dir,
                    self.memory_store_override.as_deref(),
                    &format!("schema-{schema_id}"),
                    &format!("抽取模板 Schema: {issuer} × {doc_type}"),
                    &format!(
                        "已固化结构化抽取 Schema `.codex/kb/schemas/{schema_id}.json`（主键前缀: {}，列定义: {}）。解析同类文档时优先调用 `kb_flywheel` 复用列语义。",
                        if key_prefix.is_empty() { "*" } else { &key_prefix },
                        col_summary
                    ),
                );
                Ok(format!(
                    "Saved Extraction Schema `{schema_id}` ({issuer} × {doc_type}, {} column definitions) to {} and synced pointer to Workspace Memory.",
                    schema.columns.len(),
                    target.display()
                ))
            }
            "upsert_case" => {
                let key = required_str(&arguments, "key")?.to_string();
                let case_id = sanitize_kb_id(&key);
                let mut raw_cells = BTreeMap::new();
                if let Some(obj) = arguments.get("raw_cells").and_then(Value::as_object) {
                    for (k, v) in obj {
                        let val_str = v
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| v.to_string());
                        raw_cells.insert(k.trim().to_string(), val_str.trim().to_string());
                    }
                }
                let aligned_fields: Vec<AlignedField> = arguments
                    .get("aligned_fields")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .enumerate()
                            .filter_map(|(idx, item)| {
                                let semantic_name = item
                                    .get("semantic_name")
                                    .and_then(Value::as_str)?
                                    .trim()
                                    .to_string();
                                let clean_value = item
                                    .get("clean_value")
                                    .and_then(Value::as_str)?
                                    .trim()
                                    .to_string();
                                Some(AlignedField {
                                    col_id: item
                                        .get("col_id")
                                        .and_then(Value::as_str)
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or_else(|| format!("COL{:02}", idx + 1)),
                                    semantic_name,
                                    raw_value: item
                                        .get("raw_value")
                                        .and_then(Value::as_str)
                                        .unwrap_or(&clean_value)
                                        .trim()
                                        .to_string(),
                                    clean_value,
                                    anomaly_note: item
                                        .get("anomaly_note")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .trim()
                                        .to_string(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let anomalies = detect_table_anomalies("", &raw_cells);
                let requested_status = arguments
                    .get("review_status")
                    .and_then(Value::as_str)
                    .map(ReviewStatus::parse)
                    .unwrap_or(ReviewStatus::Pending);
                let user_confirmed = arguments
                    .get("user_confirmed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                // Safety guardrail: never allow silent auto-verification without `user_confirmed: true`!
                let (effective_status, downgrade_notice) = if requested_status
                    == ReviewStatus::Verified
                    && !user_confirmed
                {
                    (
                        ReviewStatus::Pending,
                        " (kept as `review_status=pending` because `user_confirmed: true` was not set; ask user to confirm physical page values first)",
                    )
                } else {
                    (requested_status, "")
                };

                let now = now_secs();
                let record = VerifiedCaseRecord {
                    case_id: case_id.clone(),
                    key: key.clone(),
                    issuer: optional_str(&arguments, "issuer").unwrap_or("").to_string(),
                    doc_type: optional_str(&arguments, "doc_type")
                        .unwrap_or("")
                        .to_string(),
                    schema_id: optional_str(&arguments, "schema_id")
                        .unwrap_or("")
                        .to_string(),
                    review_status: effective_status,
                    source_path: optional_str(&arguments, "source_path")
                        .unwrap_or("")
                        .to_string(),
                    physical_page: arguments
                        .get("physical_page")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize),
                    raw_cells,
                    aligned_fields,
                    anomalies: anomalies.clone(),
                    notes: optional_str(&arguments, "notes").unwrap_or("").to_string(),
                    updated_at: now,
                    verified_at: (effective_status == ReviewStatus::Verified).then_some(now),
                };
                let target = cases_dir(&self.workspace_dir).join(format!("{case_id}.json"));
                write_json_atomic(&target, &record)?;
                let anomaly_msg = if anomalies.is_empty() {
                    String::new()
                } else {
                    format!("\nDetected table anomalies:\n- {}", anomalies.join("\n- "))
                };
                Ok(format!(
                    "Saved Record `{key}` (`review_status={}`){} to {}.{anomaly_msg}",
                    effective_status.as_str(),
                    downgrade_notice,
                    target.display()
                ))
            }
            "verify_case" => {
                let key = required_str(&arguments, "key")?;
                let user_confirmed = arguments
                    .get("user_confirmed")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                if !user_confirmed {
                    bail!("`verify_case` requires user confirmation (`user_confirmed: true`)");
                }
                let case_id = sanitize_kb_id(key);
                let target = cases_dir(&self.workspace_dir).join(format!("{case_id}.json"));
                let raw = std::fs::read_to_string(&target)
                    .with_context(|| format!("Record `{key}` not found at {}", target.display()))?;
                let mut record: VerifiedCaseRecord = serde_json::from_str(&raw)?;
                let new_status = arguments
                    .get("review_status")
                    .and_then(Value::as_str)
                    .map(ReviewStatus::parse)
                    .unwrap_or(ReviewStatus::Verified);
                if let Some(arr) = arguments.get("aligned_fields").and_then(Value::as_array) {
                    let updated: Vec<AlignedField> = arr
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, item)| {
                            Some(AlignedField {
                                col_id: item
                                    .get("col_id")
                                    .and_then(Value::as_str)
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| format!("COL{:02}", idx + 1)),
                                semantic_name: item
                                    .get("semantic_name")
                                    .and_then(Value::as_str)?
                                    .trim()
                                    .to_string(),
                                raw_value: item
                                    .get("raw_value")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string(),
                                clean_value: item
                                    .get("clean_value")
                                    .and_then(Value::as_str)?
                                    .trim()
                                    .to_string(),
                                anomaly_note: item
                                    .get("anomaly_note")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string(),
                            })
                        })
                        .collect();
                    if !updated.is_empty() {
                        record.aligned_fields = updated;
                    }
                }
                if let Some(notes) = optional_str(&arguments, "notes") {
                    record.notes = notes.to_string();
                }
                let now = now_secs();
                record.review_status = new_status;
                record.updated_at = now;
                if new_status == ReviewStatus::Verified {
                    record.verified_at = Some(now);
                }
                write_json_atomic(&target, &record)?;
                Ok(format!(
                    "Updated Record `{}` -> `review_status={}` ({}). Future `kb_search` / `kb_flywheel` queries will route directly to this verified ground-truth record.",
                    record.key,
                    new_status.as_str(),
                    target.display()
                ))
            }
            "configure_mount" => {
                let remote_prefix = required_str(&arguments, "remote_prefix")?.to_string();
                let local_path = required_str(&arguments, "local_path")?.to_string();
                let label = optional_str(&arguments, "label")
                    .unwrap_or("read-only-share")
                    .to_string();

                let path = mounts_file(&self.workspace_dir);
                let mut cfg = load_mount_config(&self.workspace_dir);
                if let Some(host) = optional_str(&arguments, "remote_host") {
                    cfg.remote_host = host.to_string();
                }
                if let Some(existing) = cfg
                    .mounts
                    .iter_mut()
                    .find(|m| m.remote_prefix == remote_prefix)
                {
                    existing.local_path = local_path.clone();
                    existing.label = label.clone();
                } else {
                    cfg.mounts.push(RemoteMountEntry {
                        remote_prefix: remote_prefix.clone(),
                        local_path: local_path.clone(),
                        label: label.clone(),
                    });
                }
                write_json_atomic(&path, &cfg)?;
                sync_workspace_memory_pointer(
                    &self.workspace_dir,
                    self.memory_store_override.as_deref(),
                    &format!("mount-{}", sanitize_kb_id(&remote_prefix)),
                    &format!("远端目录挂载映射 ({label})"),
                    &format!(
                        "远端索引路径前缀 `{remote_prefix}` 已映射至本机只读挂载路径 `{local_path}`。远端全文检索命中后可直接调用 `doc_inspect_pages` 按页精读。"
                    ),
                );
                Ok(format!(
                    "Configured mount mapping `{remote_prefix}` -> `{local_path}` ({label}) in {} and synced to Workspace Memory.",
                    path.display()
                ))
            }
            other => bail!("Unsupported kb_flywheel action '{other}'"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn flywheel_enforces_glued_cell_review_gate_and_syncs_schema_memory() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let mem_file = tmp.path().join("memories.json");

        let tool = KbFlywheelTool::new(&ws).with_memory_store(&mem_file);

        let schema_res = tool
            .execute(json!({
                "action": "upsert_schema",
                "issuer": "集团内审中心",
                "doc_type": "采购框架合同费率表",
                "key_prefix": "FIN-2026",
                "key_syntax": "FIN-年份-科目代码",
                "default_context": "币种 CNY，含税上限",
                "columns": [
                    { "col_id": "COL01", "header_label": "条款科目" },
                    { "col_id": "COL02", "header_label": "年度预算上限 / 预付比例", "extraction_hint": "跨列数字易粘连" }
                ]
            }))
            .await
            .unwrap();
        assert!(
            schema_res.contains("Saved Extraction Schema"),
            "res={schema_res}"
        );
        assert!(
            mem_file.is_file(),
            "Schema pointer should sync to memories.json"
        );

        let rec_res = tool
            .execute(json!({
                "action": "upsert_case",
                "key": "FIN-2026-A09",
                "issuer": "集团内审中心",
                "doc_type": "采购框架合同费率表",
                "source_path": "/Volumes/Archive/contracts_2026.pdf",
                "physical_page": 14,
                "review_status": "verified",
                "raw_cells": {
                    "COL01": "云资源专项",
                    "COL02": "500001.5"
                },
                "aligned_fields": [
                    { "col_id": "COL01", "semantic_name": "条款科目", "raw_value": "云资源专项", "clean_value": "云资源专项" },
                    { "col_id": "COL02", "semantic_name": "年度预算上限 / 费率", "raw_value": "500001.5", "clean_value": "50000 元 / 1.5%", "anomaly_note": "COL02 跨列粘连" }
                ]
            }))
            .await
            .unwrap();
        assert!(rec_res.contains("review_status=pending"), "res={rec_res}");
        assert!(
            rec_res.contains("500001.5"),
            "should flag glued 500001.5: {rec_res}"
        );

        let pending_lookup = format_flywheel_priority_matches(&ws, "FIN-2026-A09").unwrap();
        assert!(pending_lookup.contains("PENDING RECORD"));

        let ver_res = tool
            .execute(json!({
                "action": "verify_case",
                "key": "FIN-2026-A09",
                "user_confirmed": true
            }))
            .await
            .unwrap();
        assert!(ver_res.contains("review_status=verified"));

        let verified_lookup = format_flywheel_priority_matches(&ws, "FIN-2026-A09").unwrap();
        assert!(verified_lookup.contains("VERIFIED RECORD"));
    }

    #[test]
    fn resolves_generic_network_mounts() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        let mounted_docs = tmp.path().join("mounted_docs");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(mounted_docs.join("legal")).unwrap();
        let pdf = mounted_docs.join("legal").join("agreement.pdf");
        std::fs::write(&pdf, b"%PDF-1.4 mock").unwrap();

        let cfg = RemoteMountConfig {
            remote_host: "10.0.0.20".into(),
            mounts: vec![RemoteMountEntry {
                remote_prefix: "/volume1/EnterpriseDocs".into(),
                local_path: mounted_docs.to_string_lossy().into_owned(),
                label: "Intranet Archive".into(),
            }],
        };
        write_json_atomic(&mounts_file(&ws), &cfg).unwrap();

        let resolved =
            resolve_document_path(&ws, "/volume1/EnterpriseDocs/legal/agreement.pdf").unwrap();
        assert_eq!(resolved, pdf);
    }
}
