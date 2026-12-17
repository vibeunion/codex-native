//! WorkBuddy-style Human-in-the-Loop Document Table Verification Flywheel,
//! QNAP NAS -> Local Read-Only SMB Path Mapper, and Workspace Memory Sync.
//!
//! Layout under `<workspace>/.codex/kb/`:
//! - `rules/<rule_slug>.json` — Manufacturer x Category Rulebooks (part-number naming rules + `COL01..COLnn` column semantics)
//! - `cases/<case_slug>.json` — Extracted / human-reviewed item parameters (`review_status = pending | verified | rejected`)
//! - `nas_mounts.json` — QNAP NAS share prefix (`/share/CACHEDEV1_DATA/...` or `/share/...`) -> local OS SMB mount path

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
pub struct RuleColumnSpec {
    pub col_id: String,
    pub field_key: String,
    pub header_label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gluing_hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualRulebook {
    pub rule_id: String,
    pub vendor: String,
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub series_prefix: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part_number_syntax: String,
    #[serde(default)]
    pub columns: Vec<RuleColumnSpec>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_conditions: String,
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
pub struct ManualCaseRecord {
    pub case_id: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vendor: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rule_id: String,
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
pub struct NasMountEntry {
    pub nas_prefix: String,
    pub local_smb_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nas_model: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NasMountConfig {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nas_host: String,
    #[serde(default)]
    pub mounts: Vec<NasMountEntry>,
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

fn rules_dir(workspace_dir: &Path) -> PathBuf {
    kb_root(workspace_dir).join("rules")
}

fn cases_dir(workspace_dir: &Path) -> PathBuf {
    kb_root(workspace_dir).join("cases")
}

fn nas_mounts_file(workspace_dir: &Path) -> PathBuf {
    kb_root(workspace_dir).join("nas_mounts.json")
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

pub fn load_all_rulebooks(workspace_dir: &Path) -> Vec<ManualRulebook> {
    read_json_dir(&rules_dir(workspace_dir))
}

pub fn load_all_cases(workspace_dir: &Path) -> Vec<ManualCaseRecord> {
    read_json_dir(&cases_dir(workspace_dir))
}

pub fn load_nas_mount_config(workspace_dir: &Path) -> NasMountConfig {
    let path = nas_mounts_file(workspace_dir);
    let mut cfg: NasMountConfig = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    if let Ok(env_map) = std::env::var("CNX_NAS_PATH_MAP") {
        for pair in env_map.split(';') {
            let Some((nas_p, loc_p)) = pair.split_once('=') else {
                continue;
            };
            let nas_clean = nas_p.trim();
            let loc_clean = loc_p.trim();
            if !nas_clean.is_empty()
                && !loc_clean.is_empty()
                && !cfg.mounts.iter().any(|m| m.nas_prefix == nas_clean)
            {
                cfg.mounts.push(NasMountEntry {
                    nas_prefix: nas_clean.to_string(),
                    local_smb_path: loc_clean.to_string(),
                    nas_model: String::new(),
                });
            }
        }
    }
    cfg
}

/// Resolves a local path, SMB path, or QNAP NAS internal path (e.g.
/// `/share/CACHEDEV1_DATA/Manuals/spec.pdf`, `/share/Public/a.docx`, or `smb://nas/Manuals/a.pdf`)
/// to an accessible local or OS-mounted read-only SMB file path.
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
    let cfg = load_nas_mount_config(workspace_dir);

    // 2. Explicit NAS prefix mappings from `.codex/kb/nas_mounts.json` or `CNX_NAS_PATH_MAP`.
    let mut sorted_mounts = cfg.mounts.clone();
    sorted_mounts.sort_by_key(|b| std::cmp::Reverse(b.nas_prefix.len()));
    for m in &sorted_mounts {
        let prefix = m.nas_prefix.trim().trim_end_matches('/').replace('\\', "/");
        if prefix.is_empty() {
            continue;
        }
        if let Some(rel) = normalized_slashes.strip_prefix(&prefix) {
            let rel_clean = rel.trim_start_matches('/');
            let mut candidate = PathBuf::from(&m.local_smb_path);
            for seg in rel_clean.split('/').filter(|s| !s.is_empty() && *s != "..") {
                candidate.push(seg);
            }
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    // 3. Automatic QNAP QTS / QuTS hero share path normalization:
    //    `/share/CACHEDEV1_DATA/<Share>/<Rest>` or `/share/ZFS18_DATA/<Share>/<Rest>`
    //    or `/share/<Share>/<Rest>` or `smb://<host>/<Share>/<Rest>`.
    let share_and_rel: Option<(Option<String>, String, String)> = if let Some(after_smb) =
        normalized_slashes.strip_prefix("smb://")
    {
        let mut parts = after_smb.splitn(3, '/');
        let host = parts.next().map(str::to_string).filter(|s| !s.is_empty());
        let share = parts.next().unwrap_or("").to_string();
        let rest = parts.next().unwrap_or("").to_string();
        (!share.is_empty()).then_some((host, share, rest))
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
            let host = (!cfg.nas_host.trim().is_empty()).then(|| cfg.nas_host.trim().to_string());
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
        if let Some(host) = host_opt.or_else(|| std::env::var("QNAP_NAS_HOST").ok()) {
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
        "Document '{}' not found locally or via mounted SMB shares. If this path came from QNAP Qsirch/MCP, mount the read-only SMB share and register the prefix mapping via `kb_flywheel` (`action: \"configure_nas_mount\"`) or `CNX_NAS_PATH_MAP`.",
        raw_path
    )
}

/// Detects common PDF table extraction defects such as glued adjacent numeric columns
/// (e.g. `30001.2` from `3000` mA + `1.2` mm in ferrite bead datasheets), multi-decimal tokens
/// (`0.051.20`), and unmapped bare columns (`COL01..COLnn`).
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
                // Classic datasheet column gluing pattern: e.g. `3000` + `1.2` -> `30001.2` or `1500` + `0.8` -> `15000.8`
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
/// (`~/.<slug>/memories.json`) so future sessions immediately recall available Rulebooks & NAS mounts.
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

pub fn match_rulebooks_for_hint(workspace_dir: &Path, hint: &str) -> Vec<ManualRulebook> {
    let lower = hint.to_lowercase();
    load_all_rulebooks(workspace_dir)
        .into_iter()
        .filter(|rb| {
            (!rb.vendor.is_empty() && lower.contains(&rb.vendor.to_lowercase()))
                || (!rb.category.is_empty() && lower.contains(&rb.category.to_lowercase()))
                || (!rb.series_prefix.is_empty()
                    && lower.contains(&rb.series_prefix.to_lowercase()))
                || lower.contains(&rb.rule_id.to_lowercase())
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
            case.key, case.case_id, case.vendor, case.category, case.notes
        )
        .to_lowercase();
        let matched = hay.contains(&q_lower)
            || q_lower.contains(&case.key.to_lowercase())
            || (!tokens.is_empty() && tokens.iter().all(|t| hay.contains(t)));
        if !matched || case.review_status == ReviewStatus::Rejected {
            continue;
        }
        let badge = match case.review_status {
            ReviewStatus::Verified => "VERIFIED CASE — Deterministic Ground Truth",
            ReviewStatus::Pending => {
                "PENDING CASE — review_status=pending (Confirm against physical page before formal use)"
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
            "[{badge}] key=\"{}\" | vendor=\"{}\" | category=\"{}\" | source=\"{}{}\"\n{}",
            case.key, case.vendor, case.category, case.source_path, page_str, fields_str
        ));
    }

    for rb in load_all_rulebooks(workspace_dir) {
        let hay = format!(
            "{} {} {} {}",
            rb.rule_id, rb.vendor, rb.category, rb.series_prefix
        )
        .to_lowercase();
        let matched = hay.contains(&q_lower)
            || (!rb.series_prefix.is_empty() && q_lower.contains(&rb.series_prefix.to_lowercase()))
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
            "[RULEBOOK] rule_id=\"{}\" | {} × {} (series: {})\n  Columns: {}\n  Naming: {}\n  Defaults: {}",
            rb.rule_id,
            rb.vendor,
            rb.category,
            if rb.series_prefix.is_empty() { "*" } else { &rb.series_prefix },
            cols,
            rb.part_number_syntax,
            rb.default_conditions
        ));
    }

    (!sections.is_empty()).then(|| sections.join("\n\n"))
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
        "Manage deterministic Knowledge Base Cases (`.codex/kb/cases/*.json` with `review_status = pending | verified | rejected`), Manufacturer/Template Rulebooks (`.codex/kb/rules/*.json` column & naming schemas), and QNAP NAS -> local SMB share path mappings (`.codex/kb/nas_mounts.json`). Automatically syncs durable pointers into workspace memory."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["lookup", "list", "upsert_case", "verify_case", "upsert_rulebook", "configure_nas_mount"],
                    "description": "Flywheel operation to run"
                },
                "query": {
                    "type": "string",
                    "description": "For `lookup`: part number, model key, vendor, or series query"
                },
                "key": {
                    "type": "string",
                    "description": "For `upsert_case` / `verify_case`: canonical item/part identifier (e.g. 'PB2012-301/3A')"
                },
                "vendor": { "type": "string", "description": "Manufacturer or document issuer name" },
                "category": { "type": "string", "description": "Component or document category (e.g. '磁珠', '钽电容', '接口规范')" },
                "rule_id": { "type": "string", "description": "Rulebook slug/ID (auto-derived from vendor + category if omitted)" },
                "series_prefix": { "type": "string", "description": "For `upsert_rulebook`: part-number prefix (e.g. 'PB')" },
                "part_number_syntax": { "type": "string", "description": "For `upsert_rulebook`: naming rule breakdown" },
                "default_conditions": { "type": "string", "description": "For `upsert_rulebook`: series-wide operating temperature or test conditions" },
                "columns": {
                    "type": "array",
                    "description": "For `upsert_rulebook`: ordered table column semantic definitions",
                    "items": {
                        "type": "object",
                        "properties": {
                            "col_id": { "type": "string" },
                            "field_key": { "type": "string" },
                            "header_label": { "type": "string" },
                            "unit": { "type": "string" },
                            "gluing_hint": { "type": "string" }
                        },
                        "required": ["col_id", "header_label"]
                    }
                },
                "source_path": { "type": "string", "description": "Original PDF/DOCX file path on SMB/local disk" },
                "physical_page": { "type": "integer", "minimum": 1, "description": "1-indexed physical page verified in source PDF" },
                "raw_cells": {
                    "type": "object",
                    "description": "Raw unaligned cells (e.g. {\"COL01\": \"300\", \"COL04\": \"30001.2\"})"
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
                    "description": "Defaults to 'pending'. Setting 'verified' requires `user_confirmed: true`."
                },
                "user_confirmed": {
                    "type": "boolean",
                    "description": "Must be true when promoting a case to `review_status: 'verified'` after user review"
                },
                "notes": { "type": "string" },
                "nas_host": { "type": "string", "description": "For `configure_nas_mount`: QNAP NAS IP/hostname (e.g. TS-673A LAN IP)" },
                "nas_prefix": { "type": "string", "description": "For `configure_nas_mount`: QNAP path prefix (e.g. '/share/CACHEDEV1_DATA/Manuals' or '/share/Manuals')" },
                "local_smb_path": { "type": "string", "description": "For `configure_nas_mount`: local read-only SMB mount directory (e.g. 'D:\\\\005-元器件厂家手册' or '/Volumes/Manuals')" },
                "nas_model": { "type": "string", "description": "Optional NAS model note (e.g. 'QNAP TS-673A')" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .map(str::trim)
            .ok_or_else(|| anyhow!("kb_flywheel requires 'action'"))?;

        match action {
            "lookup" => {
                let q = arguments
                    .get("query")
                    .or_else(|| arguments.get("key"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("kb_flywheel `lookup` requires 'query' or 'key'"))?;
                Ok(
                    format_flywheel_priority_matches(&self.workspace_dir, q).unwrap_or_else(|| {
                        format!("No verified/pending Cases or Rulebooks matched '{q}'.")
                    }),
                )
            }
            "list" => {
                let cases = load_all_cases(&self.workspace_dir);
                let rules = load_all_rulebooks(&self.workspace_dir);
                let mounts = load_nas_mount_config(&self.workspace_dir);
                let verified = cases
                    .iter()
                    .filter(|c| c.review_status == ReviewStatus::Verified)
                    .count();
                let pending = cases
                    .iter()
                    .filter(|c| c.review_status == ReviewStatus::Pending)
                    .count();
                let mut lines = vec![format!(
                    "KB Flywheel Summary: {} case(s) ({} verified, {} pending), {} rulebook(s), {} NAS mount mapping(s).",
                    cases.len(),
                    verified,
                    pending,
                    rules.len(),
                    mounts.mounts.len()
                )];
                for rb in &rules {
                    lines.push(format!(
                        "- [Rulebook] `{}`: {} × {} ({} columns)",
                        rb.rule_id,
                        rb.vendor,
                        rb.category,
                        rb.columns.len()
                    ));
                }
                for c in &cases {
                    lines.push(format!(
                        "- [Case:{}] `{}` ({} {}) — {}",
                        c.review_status.as_str(),
                        c.key,
                        c.vendor,
                        c.category,
                        c.source_path
                    ));
                }
                for m in &mounts.mounts {
                    lines.push(format!(
                        "- [NAS Mount] `{}` -> `{}` {}",
                        m.nas_prefix,
                        m.local_smb_path,
                        if m.nas_model.is_empty() {
                            String::new()
                        } else {
                            format!("({})", m.nas_model)
                        }
                    ));
                }
                Ok(lines.join("\n"))
            }
            "upsert_rulebook" => {
                let vendor = arguments
                    .get("vendor")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("`upsert_rulebook` requires 'vendor'"))?
                    .to_string();
                let category = arguments
                    .get("category")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("`upsert_rulebook` requires 'category'"))?
                    .to_string();
                let rule_id = arguments
                    .get("rule_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(sanitize_kb_id)
                    .unwrap_or_else(|| sanitize_kb_id(&format!("{vendor}-{category}")));
                let series_prefix = arguments
                    .get("series_prefix")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let part_number_syntax = arguments
                    .get("part_number_syntax")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let default_conditions = arguments
                    .get("default_conditions")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let source_doc = arguments
                    .get("source_path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();

                let columns: Vec<RuleColumnSpec> = arguments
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
                                Some(RuleColumnSpec {
                                    col_id,
                                    field_key,
                                    header_label,
                                    unit: item
                                        .get("unit")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .trim()
                                        .to_string(),
                                    gluing_hint: item
                                        .get("gluing_hint")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .trim()
                                        .to_string(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let rb = ManualRulebook {
                    rule_id: rule_id.clone(),
                    vendor: vendor.clone(),
                    category: category.clone(),
                    series_prefix: series_prefix.clone(),
                    part_number_syntax,
                    columns,
                    default_conditions,
                    source_doc,
                    updated_at: now_secs(),
                };
                let target = rules_dir(&self.workspace_dir).join(format!("{rule_id}.json"));
                write_json_atomic(&target, &rb)?;

                let col_summary = rb
                    .columns
                    .iter()
                    .map(|c| format!("{}={}", c.col_id, c.header_label))
                    .collect::<Vec<_>>()
                    .join(", ");
                sync_workspace_memory_pointer(
                    &self.workspace_dir,
                    self.memory_store_override.as_deref(),
                    &format!("rule-{rule_id}"),
                    &format!("手册规则书: {vendor} × {category}"),
                    &format!(
                        "已固化规则书 `.codex/kb/rules/{rule_id}.json`（系列前缀: {}，列对位: {}）。解析该厂家手册时优先调用 `kb_flywheel` 复用列语义。",
                        if series_prefix.is_empty() { "*" } else { &series_prefix },
                        col_summary
                    ),
                );
                Ok(format!(
                    "Saved Rulebook `{rule_id}` ({vendor} × {category}, {} column definitions) to {} and synced pointer to Workspace Memory.",
                    rb.columns.len(),
                    target.display()
                ))
            }
            "upsert_case" => {
                let key = arguments
                    .get("key")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("`upsert_case` requires non-empty 'key'"))?
                    .to_string();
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
                let record = ManualCaseRecord {
                    case_id: case_id.clone(),
                    key: key.clone(),
                    vendor: arguments
                        .get("vendor")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    category: arguments
                        .get("category")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    rule_id: arguments
                        .get("rule_id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    review_status: effective_status,
                    source_path: arguments
                        .get("source_path")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    physical_page: arguments
                        .get("physical_page")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize),
                    raw_cells,
                    aligned_fields,
                    anomalies: anomalies.clone(),
                    notes: arguments
                        .get("notes")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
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
                    "Saved Case `{key}` (`review_status={}`){} to {}.{anomaly_msg}",
                    effective_status.as_str(),
                    downgrade_notice,
                    target.display()
                ))
            }
            "verify_case" => {
                let key = arguments
                    .get("key")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("`verify_case` requires 'key'"))?;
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
                    .with_context(|| format!("Case `{key}` not found at {}", target.display()))?;
                let mut record: ManualCaseRecord = serde_json::from_str(&raw)?;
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
                if let Some(notes) = arguments.get("notes").and_then(Value::as_str) {
                    record.notes = notes.trim().to_string();
                }
                let now = now_secs();
                record.review_status = new_status;
                record.updated_at = now;
                if new_status == ReviewStatus::Verified {
                    record.verified_at = Some(now);
                }
                write_json_atomic(&target, &record)?;
                Ok(format!(
                    "Updated Case `{}` -> `review_status={}` ({}). Future `kb_search` / `kb_flywheel` queries will route directly to this verified record.",
                    record.key,
                    new_status.as_str(),
                    target.display()
                ))
            }
            "configure_nas_mount" => {
                let nas_prefix = arguments
                    .get("nas_prefix")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("`configure_nas_mount` requires 'nas_prefix'"))?
                    .to_string();
                let local_smb_path = arguments
                    .get("local_smb_path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("`configure_nas_mount` requires 'local_smb_path'"))?
                    .to_string();
                let nas_model = arguments
                    .get("nas_model")
                    .and_then(Value::as_str)
                    .unwrap_or("QNAP TS-673A")
                    .trim()
                    .to_string();

                let path = nas_mounts_file(&self.workspace_dir);
                let mut cfg: NasMountConfig = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .unwrap_or_default();
                if let Some(host) = arguments
                    .get("nas_host")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    cfg.nas_host = host.to_string();
                }
                if let Some(existing) = cfg.mounts.iter_mut().find(|m| m.nas_prefix == nas_prefix) {
                    existing.local_smb_path = local_smb_path.clone();
                    existing.nas_model = nas_model.clone();
                } else {
                    cfg.mounts.push(NasMountEntry {
                        nas_prefix: nas_prefix.clone(),
                        local_smb_path: local_smb_path.clone(),
                        nas_model: nas_model.clone(),
                    });
                }
                write_json_atomic(&path, &cfg)?;
                sync_workspace_memory_pointer(
                    &self.workspace_dir,
                    self.memory_store_override.as_deref(),
                    &format!("nas-mount-{}", sanitize_kb_id(&nas_prefix)),
                    &format!("NAS 只读挂载映射 ({nas_model})"),
                    &format!(
                        "QNAP NAS 路径前缀 `{nas_prefix}` 已映射至本机只读 SMB 路径 `{local_smb_path}`。Qsirch MCP 检索命中后可直接调用 `doc_inspect_pages` 按页精读。"
                    ),
                );
                Ok(format!(
                    "Configured QNAP NAS mount mapping `{nas_prefix}` -> `{local_smb_path}` ({nas_model}) in {} and synced to Workspace Memory.",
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
    async fn flywheel_detects_glued_columns_enforces_review_gate_and_syncs_memory() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let mem_file = tmp.path().join("memories.json");

        let tool = KbFlywheelTool::new(&ws).with_memory_store(&mem_file);

        // 1. Save Manufacturer Rulebook (Zhenhuafu Ferrite Bead PB series)
        let rb_res = tool
            .execute(json!({
                "action": "upsert_rulebook",
                "vendor": "深圳振华富电子",
                "category": "磁珠",
                "series_prefix": "PB",
                "part_number_syntax": "PB + 尺寸(2012) + 阻抗(301=300Ω) + 额定电流(3A=3000mA)",
                "default_conditions": "工作温度 -55°C ~ +125°C",
                "columns": [
                    { "col_id": "COL01", "header_label": "阻抗 Z (Ω) ±25%" },
                    { "col_id": "COL02", "header_label": "测试条件" },
                    { "col_id": "COL03", "header_label": "直流电阻 RDC(max) (Ω)" },
                    { "col_id": "COL04", "header_label": "额定电流 (mA) / 标称厚度 (mm)", "gluing_hint": "原始抽取易粘连为 30001.2" }
                ]
            }))
            .await
            .unwrap();
        assert!(rb_res.contains("Saved Rulebook"));
        assert!(
            mem_file.is_file(),
            "Rulebook pointer should sync to memories.json"
        );

        // 2. Attempt to save Case with glued COL04=30001.2 claiming verified WITHOUT user_confirmed -> must stay pending!
        let case_res = tool
            .execute(json!({
                "action": "upsert_case",
                "key": "PB2012-301/3A",
                "vendor": "深圳振华富电子",
                "category": "磁珠",
                "source_path": "D:\\005-元器件厂家手册\\深圳振华富电子 2024版产品手册.pdf",
                "physical_page": 57,
                "review_status": "verified",
                "raw_cells": {
                    "COL01": "300",
                    "COL02": "100/0.05",
                    "COL03": "0.05",
                    "COL04": "30001.2"
                },
                "aligned_fields": [
                    { "col_id": "COL01", "semantic_name": "阻抗 Z", "raw_value": "300", "clean_value": "300 Ω ±25%" },
                    { "col_id": "COL04", "semantic_name": "额定电流 / 标称厚度", "raw_value": "30001.2", "clean_value": "3000 mA / 1.2 mm", "anomaly_note": "COL04 抽取粘连" }
                ]
            }))
            .await
            .unwrap();
        assert!(case_res.contains("review_status=pending"), "res={case_res}");
        assert!(
            case_res.contains("30001.2"),
            "should flag glued 30001.2: {case_res}"
        );

        let pending_lookup = format_flywheel_priority_matches(&ws, "PB2012-301/3A").unwrap();
        assert!(pending_lookup.contains("PENDING CASE"));

        // 3. User confirms -> promote to verified
        let ver_res = tool
            .execute(json!({
                "action": "verify_case",
                "key": "PB2012-301/3A",
                "user_confirmed": true
            }))
            .await
            .unwrap();
        assert!(ver_res.contains("review_status=verified"));

        let verified_lookup = format_flywheel_priority_matches(&ws, "PB2012-301/3A").unwrap();
        assert!(verified_lookup.contains("VERIFIED CASE"));
    }

    #[test]
    fn resolves_qnap_nas_paths_via_configured_smb_mount() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        let smb_share = tmp.path().join("smb_manuals");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(smb_share.join("振华富")).unwrap();
        let pdf = smb_share.join("振华富").join("manual.pdf");
        std::fs::write(&pdf, b"%PDF-1.4 mock").unwrap();

        let cfg = NasMountConfig {
            nas_host: "192.168.1.50".into(),
            mounts: vec![NasMountEntry {
                nas_prefix: "/share/CACHEDEV1_DATA/Manuals".into(),
                local_smb_path: smb_share.to_string_lossy().into_owned(),
                nas_model: "QNAP TS-673A".into(),
            }],
        };
        write_json_atomic(&nas_mounts_file(&ws), &cfg).unwrap();

        let resolved =
            resolve_document_path(&ws, "/share/CACHEDEV1_DATA/Manuals/振华富/manual.pdf").unwrap();
        assert_eq!(resolved, pdf);
    }
}
